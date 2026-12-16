mod management;

use super::*;
use axum::{
    body::Bytes,
    extract::{Path, Query, State, rejection::BytesRejection},
    http::{HeaderMap, Method},
};
use cnox_protocol::{Button, NotificationInput, Platform, Targets};
use model::{Delivery, Device, Invite, Membership, Notification, Pool};
use serde::de::DeserializeOwned;

pub fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| value.len() <= 160)
        .unwrap_or_default()
}

pub fn service_key<'a>(data: &'a Data, token: &str) -> Api<&'a Key> {
    let (key_id, _) = token.split_once('.').ok_or_else(unauthorized)?;
    data.keys
        .get(&format!("{key_id}.{}", hash(token)))
        .ok_or_else(unauthorized)
}

pub fn scope(data: &Data, token: &str, name: &str) -> Api<String> {
    let key = service_key(data, token)?;
    if !key.scopes.contains(name) {
        return Err(forbidden());
    }
    Ok(key.owner.clone())
}

pub fn device_id<'a>(data: &Data, token: &'a str) -> Api<&'a str> {
    let (name, _) = token.split_once('.').ok_or_else(unauthorized)?;
    data.devices
        .get(name)
        .filter(|device| equal(&device.digest, &hash(token)))
        .map(|_| name)
        .ok_or_else(unauthorized)
}

fn parse<T: DeserializeOwned>(body: &Value) -> Api<T> {
    serde_json::from_value(body.clone()).map_err(|_| invalid("Invalid request payload"))
}

fn string<'a>(body: &'a Value, key: &str, max: usize) -> Api<&'a str> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= max)
        .ok_or_else(|| invalid("Invalid or missing text field"))
}

fn optional_text(body: &Value, key: &str, max: usize) -> Api<String> {
    match body.get(key) {
        None => Ok(String::new()),
        Some(value) => value
            .as_str()
            .filter(|value| value.len() <= max)
            .map(str::to_owned)
            .ok_or_else(|| invalid("Invalid text field")),
    }
}

fn validate_name(name: &str) -> Api<()> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(invalid("Invalid name"));
    }
    Ok(())
}

#[derive(Default, Deserialize)]
pub(super) struct Page {
    #[serde(default)]
    after: String,
    limit: Option<usize>,
}

impl Page {
    fn list<'a, T>(
        &self,
        entries: impl Iterator<Item = (&'a String, T)>,
        render: impl Fn(&String, T) -> Value,
    ) -> (Vec<Value>, Option<String>) {
        let limit = self.limit.unwrap_or(50).clamp(1, 100);
        let mut iter = entries
            .filter(|(id, _)| **id > self.after)
            .take(limit + 1)
            .peekable();
        let mut items = Vec::new();
        let mut last = None;
        for _ in 0..limit {
            let Some((id, item)) = iter.next() else { break };
            items.push(render(id, item));
            last = Some(id.clone());
        }
        (items, iter.peek().and(last))
    }
}

pub async fn handle(
    State(app): State<App>,
    Path(path): Path<String>,
    page: Result<Query<Page>, axum::extract::rejection::QueryRejection>,
    method: Method,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Api<impl IntoResponse> {
    let _request = app
        .requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    app.rate("http", 2000, Duration::from_secs(1))?;
    let Query(page) = page.map_err(|_| invalid("Invalid query"))?;
    let bytes = body.map_err(|error| {
        Fault(
            error.status(),
            "INVALID_BODY",
            "Unable to read request body",
        )
    })?;
    let body = if bytes.is_empty() {
        json!({})
    } else {
        if !headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.split(';').next() == Some("application/json"))
        {
            return Err(Fault(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "CONTENT_TYPE",
                "Expected application/json",
            ));
        }
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid JSON"))?
    };
    let token = bearer(&headers).to_owned();
    let idempotency = headers
        .get("idempotency-key")
        .map(|value| {
            value
                .to_str()
                .ok()
                .filter(|value| !value.is_empty() && value.len() <= 128)
                .map(str::to_owned)
                .ok_or_else(|| invalid("Invalid Idempotency-Key"))
        })
        .transpose()?;
    let public_url = app.config.public_url.clone();
    let write_path = path.clone();
    let write_method = method.clone();
    let segments: Vec<_> = path.split('/').collect();
    let response = if method == Method::GET {
        if matches!(
            segments.as_slice(),
            ["pools", "preview"] | ["management", "preview"]
        ) {
            app.rate("invite", 30, Duration::from_secs(60))?;
        }
        let data = app.data.read().unwrap();
        read(&app, &data, &segments, &token, &page)?
    } else {
        match segments.as_slice() {
            ["devices", "register"] => app.rate("register", 30, Duration::from_secs(60))?,
            ["pools", "join"] | ["pools", "preview"] | ["management", "enroll" | "preview"] => {
                app.rate("invite", 30, Duration::from_secs(60))?
            }
            _ => {}
        }
        app.write(move |data| {
            data.prune();
            mutate(
                data,
                &write_method,
                &write_path.split('/').collect::<Vec<_>>(),
                &token,
                body,
                idempotency,
                &public_url,
            )
        })
        .await?
    };
    let status = if method == Method::POST
        && matches!(
            segments.as_slice(),
            ["devices", "register"]
                | ["pools"]
                | ["pools", _, "invites"]
                | ["management", "services"]
        ) {
        StatusCode::CREATED
    } else if method == Method::POST && segments == ["notifications"] {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, axum::Json(response)))
}

fn pool_view(pool_id: &str, pool: &Pool) -> Value {
    json!({"pool_id":pool_id,"name":pool.name,"description":pool.description,"provider":pool.owner,"platforms":pool.platforms})
}

fn device_view(app: &App, name: &str, device: &Device) -> Value {
    let online = app.online.lock().unwrap().contains_key(name);
    json!({"device_id":name,"name":device.name,"platform":device.platform,"os_version":device.os_version,
        "version":device.version,"capabilities":device.capabilities,"registered_at":device.registered_at,"last_seen":device.last_seen,
        "status":if online { "online" } else { "offline" }})
}

fn owned_pool<'a>(data: &'a Data, pool: &str, owner: &str) -> Api<&'a Pool> {
    data.pools
        .get(pool)
        .filter(|pool| pool.owner == owner)
        .ok_or_else(missing)
}

fn owned_notification<'a>(data: &'a Data, name: &str, owner: &str) -> Api<&'a Notification> {
    data.notifications
        .get(name)
        .filter(|item| item.owner == owner)
        .ok_or_else(missing)
}

fn read(app: &App, data: &Data, path: &[&str], token: &str, page: &Page) -> Api {
    match path {
        ["info"] => Ok(
            json!({"ok":true,"name":"CNox","protocol_versions":[1],"public_url":app.config.public_url}),
        ),
        ["devices", name] => {
            if device_id(data, token)? != *name {
                return Err(missing());
            }
            let device = data.devices.get(*name).ok_or_else(missing)?;
            let (pools, next) = page.list(
                data.pools.iter().filter_map(|(id, pool)| {
                    pool.members
                        .get(*name)
                        .map(|membership| (id, (pool, membership)))
                }),
                |id, (pool, membership)| {
                    let mut view = pool_view(id, pool);
                    view["membership"] = json!(membership);
                    view
                },
            );
            Ok(json!({"ok":true,"device":device_view(app,name,device),"pools":pools,"next":next}))
        }
        ["pools"] => {
            let owner = scope(data, token, "pools")?;
            let (pools, next) = page.list(
                data.pools.iter().filter(|(_, pool)| pool.owner == owner),
                |id, pool| pool_view(id, pool),
            );
            Ok(json!({"ok":true,"pools":pools,"next":next}))
        }
        ["pools", name] => {
            let pool = if let Ok(device) = device_id(data, token) {
                data.pools
                    .get(*name)
                    .filter(|pool| pool.members.contains_key(device))
                    .ok_or_else(missing)?
            } else {
                owned_pool(data, name, &scope(data, token, "pools")?)?
            };
            Ok(json!({"ok":true,"pool":pool_view(name,pool)}))
        }
        ["pools", name, "devices"] => {
            let pool = owned_pool(data, name, &scope(data, token, "pools")?)?;
            let (devices, next) = page.list(
                pool.members
                    .keys()
                    .filter_map(|id| data.devices.get(id).map(|device| (id, device))),
                |id, device| device_view(app, id, device),
            );
            Ok(json!({"ok":true,"devices":devices,"next":next}))
        }
        ["notifications", name] => {
            let item = owned_notification(data, name, &scope(data, token, "notifications")?)?;
            Ok(json!({"ok":true,"notification":notification_view(name,item)}))
        }
        ["notifications", name, "delivery"] => {
            let item = owned_notification(data, name, &scope(data, token, "notifications")?)?;
            let (delivery, next) = page.list(
                item.targets.iter(),
                |id, state| json!({"device_id":id,"delivery":state}),
            );
            Ok(json!({"ok":true,"delivery":delivery,"next":next}))
        }
        ["management", rest @ ..] => management::read(app, data, rest, token, page),
        _ => Err(missing()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    name: String,
    platform: Platform,
    #[serde(default)]
    os_version: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    capabilities: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreatePool {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    platforms: Vec<Platform>,
    invite: Option<InviteOptions>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct InviteOptions {
    enabled: bool,
    expires_in: u64,
    max_uses: u32,
}

impl Default for InviteOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            expires_in: 3600,
            max_uses: 1,
        }
    }
}

fn make_invite(data: &mut Data, pool: &str, options: InviteOptions, public_url: &str) -> Api {
    if !options.enabled
        || !(1..=10000).contains(&options.max_uses)
        || !(1..=604800).contains(&options.expires_in)
    {
        return Err(invalid("Invalid invitation options"));
    }
    let code = (0..32)
        .map(|_| rand::rng().random_range(1_000_000..10_000_000).to_string())
        .find(|code| {
            let prefix = format!("{code}.");
            !data
                .invites
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&prefix))
        })
        .ok_or_else(busy)?;
    // QR and link carry a separate unguessable secret while sharing use limits.
    let token = secret();
    let key = format!("{code}.{}", hash(&token));
    let mut uri = url::Url::parse("cnox://join").unwrap();
    uri.query_pairs_mut()
        .append_pair("v", "1")
        .append_pair("server", public_url)
        .append_pair("invite", &format!("{code}.{token}"));
    let svg = qrcode::QrCode::new(uri.as_str())
        .map_err(|_| invalid("Invitation URI too long"))?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(256, 256)
        .build();
    let expires_at = now() + options.expires_in;
    data.invites.insert(
        key,
        Invite {
            pool_id: pool.into(),
            expires_at,
            remaining: options.max_uses,
        },
    );
    Ok(
        json!({"ok":true,"pool_id":pool,"invite_id":code,"invite_uri":uri.as_str(),"qr_data":uri.as_str(),"qr_svg":svg,"expires_at":expires_at}),
    )
}

fn invite_key(data: &Data, input: &str) -> Api<String> {
    let (code, token) = input
        .split_once('.')
        .map_or((input, None), |(code, token)| (code, Some(token)));
    if code.len() != 7 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(missing());
    }
    let prefix = format!("{code}.");
    let (key, invite) = data
        .invites
        .range(prefix.clone()..)
        .next()
        .filter(|(key, _)| key.starts_with(&prefix))
        .ok_or_else(missing)?;
    if invite.expires_at <= now()
        || invite.remaining == 0
        || token.is_some_and(|token| !equal(&key[prefix.len()..], &hash(token)))
    {
        return Err(missing());
    }
    Ok(key.clone())
}

fn notification_view(name: &str, item: &Notification) -> Value {
    json!({"notification_id":name,"content":item.input,"created_at":item.created_at,"expires_at":item.expires_at,"revoked_at":item.revoked_at})
}

fn delivery_event(name: &str, item: &Notification, pool: &str, op: &str) -> Envelope {
    let mut view = notification_view(name, item);
    view["pool_id"] = json!(pool);
    // Internal addressing and deduplication metadata is service-only.
    for field in ["targets", "pool_id", "pool_ids", "deduplication_key"] {
        view["content"].as_object_mut().unwrap().remove(field);
    }
    Envelope::new(op, view)
}

pub fn send(
    data: &mut Data,
    owner: &str,
    mut input: NotificationInput,
    idempotency: Option<String>,
) -> Api {
    validate_notification(&input)?;
    let mut pools: BTreeSet<_> = input.pool_ids.iter().cloned().collect();
    pools.extend(input.pool_id.iter().cloned());
    if pools.is_empty() || pools.len() > 16 {
        return Err(invalid("Expected between one and sixteen pools"));
    }
    for pool in &pools {
        owned_pool(data, pool, owner)?;
    }
    input.pool_id = None;
    input.pool_ids = pools.iter().cloned().collect();
    let fingerprint = hash(&serde_json::to_string(&input).map_err(storage_error)?);
    let duplicate = data.notifications.iter().find(|(_, item)| {
        item.owner == owner
            && (idempotency
                .as_ref()
                .is_some_and(|key| item.idempotency.as_ref() == Some(key))
                || (item.expires_at > now()
                    && item.input.pool_ids == input.pool_ids
                    && input
                        .deduplication_key
                        .as_ref()
                        .is_some_and(|key| item.input.deduplication_key.as_ref() == Some(key))))
    });
    if let Some((name, item)) = duplicate {
        if item.fingerprint != fingerprint {
            return Err(conflict("Duplicate key used with a different request"));
        }
        return Ok(accepted(name, item));
    }
    let mut targets = BTreeMap::new();
    for pool_id in &pools {
        for device_id in data.pools[pool_id].members.keys() {
            let device = &data.devices[device_id];
            let matches = match &input.targets {
                Targets::All => true,
                Targets::Devices { device_ids } => device_ids.contains(device_id),
                Targets::Platform { platform } => device.platform == *platform,
            };
            if matches {
                targets.entry(device_id.clone()).or_insert(Delivery {
                    pool_id: pool_id.clone(),
                    delivered: false,
                    read: false,
                    removed: false,
                });
            }
        }
    }
    if let Targets::Devices { device_ids } = &input.targets
        && (device_ids.is_empty()
            || device_ids
                .iter()
                .any(|device| !targets.contains_key(device)))
    {
        return Err(Fault(
            StatusCode::FORBIDDEN,
            "DEVICE_NOT_SUBSCRIBED",
            "Device is not subscribed to an authorized pool",
        ));
    }
    let name = id("ntf");
    let time = now();
    let item = Notification {
        owner: owner.into(),
        created_at: time,
        expires_at: time + input.ttl_seconds.unwrap_or(86400),
        input,
        revoked_at: None,
        targets,
        idempotency,
        fingerprint,
    };
    for (device, target) in &item.targets {
        data.enqueue(
            device,
            delivery_event(&name, &item, &target.pool_id, "notification.deliver"),
            false,
        )?;
    }
    let response = accepted(&name, &item);
    data.notifications.insert(name, item);
    Ok(response)
}

fn accepted(id: &str, item: &Notification) -> Value {
    json!({"ok":true,"notification_id":id,"status":"accepted","target_count":item.targets.len()})
}

fn validate_notification(input: &NotificationInput) -> Api<()> {
    if input.title.trim().is_empty()
        || input.title.len() > 256
        || input.description.len() > 8192
        || input.buttons.len() > 4
        || input.buttons.iter().any(|button| !button.valid())
        || input
            .buttons
            .iter()
            .map(Button::id)
            .collect::<BTreeSet<_>>()
            .len()
            != input.buttons.len()
        || input
            .ttl_seconds
            .is_some_and(|ttl| ttl == 0 || ttl > RETAIN)
        || input.metadata.to_string().len() > 4096
        || input.pool_ids.len() > 16
        || matches!(&input.targets, Targets::Devices { device_ids } if device_ids.len() > 1000)
        || [&input.icon, &input.image]
            .into_iter()
            .flatten()
            .any(|url| !cnox_protocol::web_url(url))
        || [&input.grouping_key, &input.deduplication_key]
            .into_iter()
            .flatten()
            .any(|key| key.is_empty() || key.len() > 128)
    {
        return Err(invalid("Invalid notification properties"));
    }
    Ok(())
}

pub fn detach(data: &mut Data, pool: &str, device: &str, reason: &str, ban: bool) -> Api<()> {
    let item = data.pools.get_mut(pool).ok_or_else(missing)?;
    if item.members.remove(device).is_none() {
        return Err(missing());
    }
    if ban {
        item.bans.insert(device.into());
    }
    for service in data.services.values_mut() {
        if let Some(config) = service.enrollments.get_mut(device) {
            config.pools.remove(pool);
        }
    }
    data.devices
        .get_mut(device)
        .ok_or_else(missing)?
        .queue
        .retain(|_, event| {
            !matches!(
                event.op.as_str(),
                "notification.deliver" | "notification.update"
            ) || event.data["pool_id"] != pool
        });
    data.enqueue(
        device,
        Envelope::new(
            "pool.disconnected",
            json!({"pool_id":pool,"reason":reason,"created_at":now()}),
        ),
        true,
    )
}

fn revoke(data: &mut Data, name: &str, owner: &str) -> Api {
    let item = owned_notification(data, name, owner)?;
    if item.revoked_at.is_none() {
        let targets: Vec<_> = item.targets.keys().cloned().collect();
        data.notifications.get_mut(name).unwrap().revoked_at = Some(now());
        for device in targets {
            if let Some(record) = data.devices.get_mut(&device) {
                record
                    .queue
                    .retain(|_, event| event.data["notification_id"] != name);
                data.enqueue(
                    &device,
                    Envelope::new(
                        "notification.revoke",
                        json!({"notification_id":name,"created_at":now()}),
                    ),
                    true,
                )?;
            }
        }
    }
    let item = &data.notifications[name];
    let confirmed = item
        .targets
        .values()
        .filter(|target| target.removed)
        .count();
    Ok(
        json!({"ok":true,"notification_id":name,"status":"revoked","removal_confirmed":confirmed,"removal_pending":item.targets.len()-confirmed}),
    )
}

fn mutate(
    data: &mut Data,
    method: &Method,
    path: &[&str],
    token: &str,
    body: Value,
    idem: Option<String>,
    public_url: &str,
) -> Api {
    match (method, path) {
        (&Method::POST, ["devices", "register"]) => {
            let input: Registration = parse(&body)?;
            validate_name(&input.name)?;
            if input.os_version.len() > 128
                || input.version.len() > 32
                || input.capabilities.len() > 32
                || input
                    .capabilities
                    .iter()
                    .any(|capability| capability.len() > 64)
            {
                return Err(invalid("Invalid device metadata"));
            }
            let device_id = id("dev");
            let credential = format!("{device_id}.{}", secret());
            let time = now();
            data.devices.insert(
                device_id.clone(),
                Device {
                    name: input.name,
                    platform: input.platform,
                    os_version: input.os_version,
                    version: input.version,
                    capabilities: input.capabilities,
                    registered_at: time,
                    last_seen: time,
                    digest: hash(&credential),
                    queue: BTreeMap::new(),
                },
            );
            Ok(json!({"ok":true,"device_id":device_id,"credential":credential}))
        }
        (&Method::PATCH, ["devices", name]) => {
            if device_id(data, token)? != *name {
                return Err(missing());
            }
            let device = data.devices.get_mut(*name).unwrap();
            let mut response = json!({"ok":true,"device_id":name});
            if body.get("name").is_some() {
                let new_name = string(&body, "name", 128)?;
                validate_name(new_name)?;
                device.name = new_name.into();
            }
            if body["rotate_credential"] == true {
                let credential = format!("{name}.{}", secret());
                device.digest = hash(&credential);
                response["credential"] = json!(credential);
            }
            Ok(response)
        }
        (&Method::DELETE, ["devices", name]) => {
            if device_id(data, token)? != *name {
                return Err(missing());
            }
            for pool in data.pools.values_mut() {
                pool.members.remove(*name);
                pool.bans.remove(*name);
            }
            for service in data.services.values_mut() {
                service.enrollments.remove(*name);
            }
            for item in data.notifications.values_mut() {
                item.targets.remove(*name);
            }
            data.callbacks.retain(|_, item| item.device_id != *name);
            data.devices.remove(*name);
            Ok(json!({"ok":true}))
        }
        (&Method::POST, ["pools"]) => {
            let owner = scope(data, token, "pools")?;
            let input: CreatePool = parse(&body)?;
            validate_name(&input.name)?;
            if input.description.len() > 2048 || input.platforms.len() > 3 {
                return Err(invalid("Invalid pool properties"));
            }
            let name = id("pool");
            data.pools.insert(
                name.clone(),
                Pool {
                    owner,
                    name: input.name,
                    description: input.description,
                    platforms: input.platforms,
                    members: BTreeMap::new(),
                    bans: BTreeSet::new(),
                },
            );
            match input.invite {
                Some(options) if options.enabled => make_invite(data, &name, options, public_url),
                _ => Ok(json!({"ok":true,"pool_id":name})),
            }
        }
        (&Method::PATCH, ["pools", name]) => {
            owned_pool(data, name, &scope(data, token, "pools")?)?;
            let pool = data.pools.get_mut(*name).unwrap();
            if body.get("name").is_some() {
                let value = string(&body, "name", 128)?;
                validate_name(value)?;
                pool.name = value.into();
            }
            if body.get("description").is_some() {
                pool.description = optional_text(&body, "description", 2048)?;
            }
            if let Some(platforms) = body.get("platforms") {
                let platforms: Vec<Platform> = parse(platforms)?;
                if platforms.len() > 3 {
                    return Err(invalid("Invalid platform restrictions"));
                }
                let removed: Vec<_> = pool
                    .members
                    .keys()
                    .filter(|name| {
                        !platforms.is_empty() && !platforms.contains(&data.devices[*name].platform)
                    })
                    .cloned()
                    .collect();
                pool.platforms = platforms;
                for device in removed {
                    detach(data, name, &device, "Platform restriction", false)?;
                }
            }
            Ok(json!({"ok":true,"pool":pool_view(name,&data.pools[*name])}))
        }
        (&Method::DELETE, ["pools", name]) => {
            let devices: Vec<_> = owned_pool(data, name, &scope(data, token, "pools")?)?
                .members
                .keys()
                .cloned()
                .collect();
            for device in devices {
                detach(data, name, &device, "Pool deleted", false)?;
            }
            data.invites.retain(|_, invite| invite.pool_id != *name);
            data.pools.remove(*name);
            Ok(json!({"ok":true}))
        }
        (&Method::POST, ["pools", name, "invites"]) => {
            owned_pool(data, name, &scope(data, token, "pools")?)?;
            make_invite(data, name, parse(&body)?, public_url)
        }
        (&Method::DELETE, ["pools", name, "invites", code]) => {
            owned_pool(data, name, &scope(data, token, "pools")?)?;
            let code = invite_key(data, code)?;
            if data
                .invites
                .get(&code)
                .is_none_or(|value| value.pool_id != *name)
            {
                return Err(missing());
            }
            data.invites.remove(&code);
            Ok(json!({"ok":true}))
        }
        (&Method::POST, ["pools", action @ ("join" | "preview")]) => {
            let device = device_id(data, token)?;
            let key = invite_key(data, string(&body, "invite", 80)?)?;
            let pool_id = data.invites[&key].pool_id.clone();
            let pool = data.pools.get_mut(&pool_id).ok_or_else(missing)?;
            if pool.bans.contains(device)
                || (!pool.platforms.is_empty()
                    && !pool.platforms.contains(&data.devices[device].platform))
            {
                return Err(forbidden());
            }
            if *action == "join" && !pool.members.contains_key(device) {
                pool.members.insert(
                    device.into(),
                    Membership {
                        joined_at: now(),
                        managed_by: None,
                    },
                );
                data.invites.get_mut(&key).unwrap().remaining -= 1;
            }
            Ok(
                json!({"ok":true,"pool":pool_view(&pool_id,pool),"server":public_url,"permissions":["notifications.receive"]}),
            )
        }
        (&Method::POST, ["pools", name, "leave"]) => {
            let device = device_id(data, token)?;
            detach(data, name, device, "Device left", false)?;
            Ok(json!({"ok":true}))
        }
        (&Method::DELETE, ["pools", name, "devices", device]) => {
            let owner = scope(data, token, "pools")?;
            owned_pool(data, name, &owner)?;
            detach(
                data,
                name,
                device,
                &optional_text(&body, "reason", 1024)?,
                body["ban"] == true,
            )?;
            tracing::info!(%owner, pool_id = %name, device_id = %device, "pool membership removed");
            Ok(json!({"ok":true,"device_id":device,"status":"disconnected"}))
        }
        (&Method::POST, ["notifications"]) => send(
            data,
            &scope(data, token, "notifications")?,
            parse(&body)?,
            idem,
        ),
        (&Method::DELETE, ["notifications", name]) => {
            revoke(data, name, &scope(data, token, "notifications")?)
        }
        (&Method::PATCH, ["notifications", name]) => {
            let owner = scope(data, token, "notifications")?;
            let mut item = owned_notification(data, name, &owner)?.clone();
            if item.revoked_at.is_some() || item.expires_at <= now() {
                return Err(conflict("Notification is inactive"));
            }
            if body.get("title").is_some() {
                item.input.title = string(&body, "title", 256)?.into();
            }
            if body.get("description").is_some() {
                item.input.description = optional_text(&body, "description", 8192)?;
            }
            if let Some(value) = body.get("priority") {
                item.input.priority = parse(value)?;
            }
            validate_notification(&item.input)?;
            for (device, target) in &item.targets {
                if data
                    .pools
                    .get(&target.pool_id)
                    .is_some_and(|pool| pool.members.contains_key(device))
                {
                    data.devices
                        .get_mut(device)
                        .unwrap()
                        .queue
                        .retain(|_, event| event.data["notification_id"] != *name);
                    item_delivery_update(data, name, &item, device, target)?;
                }
            }
            data.notifications.insert((*name).into(), item);
            Ok(json!({"ok":true,"notification_id":name,"status":"updated"}))
        }
        (_, ["management", rest @ ..]) => {
            management::mutate(data, method, rest, token, body, public_url)
        }
        _ => Err(missing()),
    }
}

fn item_delivery_update(
    data: &mut Data,
    name: &str,
    item: &Notification,
    device: &str,
    target: &Delivery,
) -> Api<()> {
    let operation = if target.delivered {
        "notification.update"
    } else {
        "notification.deliver"
    };
    data.enqueue(
        device,
        delivery_event(name, item, &target.pool_id, operation),
        false,
    )
}
