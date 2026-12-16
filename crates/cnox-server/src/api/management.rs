use super::*;
use model::{ManagedConfig, Service};

const PERMISSIONS: &[&str] = &[
    "devices.list",
    "pools.assign",
    "pools.remove",
    "notifications.send",
    "config.sync",
];

fn service_view(name: &str, service: &Service) -> Value {
    json!({"service_id":name,"name":service.name,"description":service.description,"provider":service.owner,"permissions":service.permissions})
}

fn owned<'a>(data: &'a Data, name: &str, token: &str) -> Api<&'a Service> {
    let owner = scope(data, token, "management")?;
    data.services
        .get(name)
        .filter(|service| service.owner == owner)
        .ok_or_else(missing)
}

fn permitted(service: &Service, permission: &str) -> Api<()> {
    if service.permissions.contains(permission) {
        Ok(())
    } else {
        Err(forbidden())
    }
}

pub(super) fn read(app: &App, data: &Data, path: &[&str], token: &str, page: &Page) -> Api {
    match path {
        ["services"] => {
            let owner = scope(data, token, "management")?;
            let (services, next) = page.list(
                data.services
                    .iter()
                    .filter(|(_, service)| service.owner == owner),
                |id, service| service_view(id, service),
            );
            Ok(json!({"ok":true,"services":services,"next":next}))
        }
        ["services", name] => {
            Ok(json!({"ok":true,"service":service_view(name,owned(data,name,token)?)}))
        }
        ["services", name, "devices"] => {
            let service = owned(data, name, token)?;
            permitted(service, "devices.list")?;
            let (devices, next) = page.list(
                service
                    .enrollments
                    .keys()
                    .filter_map(|id| data.devices.get(id).map(|device| (id, device))),
                |id, device| device_view(app, id, device),
            );
            Ok(json!({"ok":true,"devices":devices,"next":next}))
        }
        ["services", name, "devices", device, "config"] => {
            let config = if device_id(data, token).is_ok_and(|id| id == *device) {
                data.services
                    .get(*name)
                    .and_then(|service| service.enrollments.get(*device))
            } else {
                let service = owned(data, name, token)?;
                permitted(service, "config.sync")?;
                service.enrollments.get(*device)
            }
            .ok_or_else(missing)?;
            Ok(json!({"ok":true,"config":config}))
        }
        _ => Err(missing()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceInput {
    name: String,
    #[serde(default)]
    description: String,
    permissions: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigInput {
    config_version: u64,
    pools: Vec<PoolRef>,
    #[serde(default)]
    groups: BTreeSet<String>,
}

#[derive(Deserialize)]
struct PoolRef {
    pool_id: String,
}

fn remove_enrollment(data: &mut Data, name: &str, device: &str) -> Api<()> {
    let config = data
        .services
        .get_mut(name)
        .unwrap()
        .enrollments
        .remove(device)
        .ok_or_else(missing)?;
    for pool in config.pools {
        if data
            .pools
            .get(&pool)
            .and_then(|pool| pool.members.get(device))
            .is_some_and(|member| member.managed_by.as_deref() == Some(name))
        {
            detach(data, &pool, device, "Management enrollment revoked", false)?;
        }
    }
    data.enqueue(
        device,
        Envelope::new(
            "config.revoked",
            json!({"service_id":name,"created_at":now()}),
        ),
        true,
    )
}

pub(super) fn mutate(
    data: &mut Data,
    method: &Method,
    path: &[&str],
    token: &str,
    body: Value,
    public_url: &str,
) -> Api {
    match (method, path) {
        (&Method::POST, ["services"]) => {
            let owner = scope(data, token, "management")?;
            let input: ServiceInput = parse(&body)?;
            validate_name(&input.name)?;
            if input.description.len() > 2048
                || !input
                    .permissions
                    .iter()
                    .all(|permission| PERMISSIONS.contains(&permission.as_str()))
            {
                return Err(invalid("Invalid management service properties"));
            }
            let name = id("svc");
            let service = Service {
                owner,
                name: input.name,
                description: input.description,
                permissions: input.permissions,
                enrollments: BTreeMap::new(),
                invites: BTreeMap::new(),
            };
            let view = service_view(&name, &service);
            data.services.insert(name.clone(), service);
            Ok(json!({"ok":true,"service_id":name,"service":view}))
        }
        (&Method::PATCH, ["services", name]) => {
            owned(data, name, token)?;
            let service = data.services.get_mut(*name).unwrap();
            if body.get("name").is_some() {
                let value = string(&body, "name", 128)?;
                validate_name(value)?;
                service.name = value.into();
            }
            if body.get("description").is_some() {
                service.description = optional_text(&body, "description", 2048)?;
            }
            Ok(json!({"ok":true,"service":service_view(name,service)}))
        }
        (&Method::DELETE, ["services", name]) => {
            let devices: Vec<_> = owned(data, name, token)?
                .enrollments
                .keys()
                .cloned()
                .collect();
            for device in devices {
                remove_enrollment(data, name, &device)?;
            }
            data.services.remove(*name);
            Ok(json!({"ok":true}))
        }
        (&Method::POST, ["services", name, "enroll"]) => {
            owned(data, name, token)?;
            let options: InviteOptions = parse(&body)?;
            if !options.enabled
                || !(1..=604800).contains(&options.expires_in)
                || !(1..=10000).contains(&options.max_uses)
            {
                return Err(invalid("Invalid invitation options"));
            }
            let token = secret();
            let expires = now() + options.expires_in;
            let service = data.services.get_mut(*name).unwrap();
            service
                .invites
                .insert(hash(&token), (expires, options.max_uses));
            let invite = format!("{name}.{token}");
            let mut uri = url::Url::parse("cnox://enroll").unwrap();
            uri.query_pairs_mut()
                .append_pair("v", "1")
                .append_pair("server", public_url)
                .append_pair("invite", &invite);
            let svg = qrcode::QrCode::new(uri.as_str())
                .map_err(|_| invalid("Invitation URI too long"))?
                .render::<qrcode::render::svg::Color>()
                .min_dimensions(256, 256)
                .build();
            Ok(
                json!({"ok":true,"invite":invite,"invite_uri":uri.as_str(),"qr_svg":svg,"expires_at":expires}),
            )
        }
        (&Method::POST, [action @ ("enroll" | "preview")]) => {
            let device = device_id(data, token)?;
            let (name, secret) = string(&body, "invite", 128)?
                .split_once('.')
                .ok_or_else(missing)?;
            let service = data.services.get_mut(name).ok_or_else(missing)?;
            let invite = service
                .invites
                .get_mut(&hash(secret))
                .filter(|(expires, uses)| *expires > now() && *uses > 0)
                .ok_or_else(missing)?;
            if *action == "enroll" && !service.enrollments.contains_key(device) {
                service
                    .enrollments
                    .insert(device.into(), ManagedConfig::default());
                invite.1 -= 1;
            }
            Ok(json!({"ok":true,"service":service_view(name,service),"server":public_url}))
        }
        (&Method::DELETE, ["services", name, "devices", device]) => {
            if device_id(data, token).is_ok_and(|id| id == *device) {
                data.services.get(*name).ok_or_else(missing)?;
            } else {
                owned(data, name, token)?;
            }
            remove_enrollment(data, name, device)?;
            Ok(json!({"ok":true}))
        }
        (&Method::PUT, ["services", name, "devices", device, "config"]) => {
            let service = owned(data, name, token)?;
            permitted(service, "config.sync")?;
            let input: ConfigInput = parse(&body)?;
            let previous = service
                .enrollments
                .get(*device)
                .ok_or_else(missing)?
                .clone();
            if input.pools.len() > 100
                || input.groups.len() > 32
                || input
                    .groups
                    .iter()
                    .any(|group| validate_name(group).is_err())
            {
                return Err(invalid("Invalid configuration"));
            }
            let desired: BTreeSet<_> = input.pools.into_iter().map(|pool| pool.pool_id).collect();
            if input.config_version == previous.version
                && desired == previous.pools
                && input.groups == previous.groups
            {
                return Ok(json!({"ok":true,"config_version":previous.version}));
            }
            if input.config_version <= previous.version {
                return Err(conflict("Configuration version must increase"));
            }
            let add: Vec<_> = desired.difference(&previous.pools).cloned().collect();
            let remove: Vec<_> = previous.pools.difference(&desired).cloned().collect();
            if !add.is_empty() {
                permitted(service, "pools.assign")?;
            }
            if !remove.is_empty() {
                permitted(service, "pools.remove")?;
            }
            let mut added = Vec::new();
            for pool_id in &add {
                let pool = owned_pool(data, pool_id, &service.owner)?;
                if pool.bans.contains(*device)
                    || (!pool.platforms.is_empty()
                        && !pool.platforms.contains(&data.devices[*device].platform))
                {
                    return Err(forbidden());
                }
                if pool.members.contains_key(*device) {
                    return Err(conflict(
                        "Pool is already joined outside this management service",
                    ));
                }
                added.push(pool_view(pool_id, pool));
            }
            for pool in &remove {
                detach(
                    data,
                    pool,
                    device,
                    "Management configuration changed",
                    false,
                )?;
            }
            for pool in &add {
                data.pools.get_mut(pool).unwrap().members.insert(
                    (*device).into(),
                    Membership {
                        joined_at: now(),
                        managed_by: Some((*name).into()),
                    },
                );
            }
            let config = data
                .services
                .get_mut(*name)
                .unwrap()
                .enrollments
                .get_mut(*device)
                .unwrap();
            config.pools = desired;
            config.version = input.config_version;
            config.groups = input.groups;
            let groups = config.groups.clone();
            data.enqueue(
                device,
                Envelope::new(
                    "config.sync",
                    json!({"service_id":name,"config_version":input.config_version,
                "added":added,"removed":remove,"groups":groups,"created_at":now()}),
                ),
                true,
            )?;
            Ok(json!({"ok":true,"config_version":input.config_version}))
        }
        _ => Err(missing()),
    }
}
