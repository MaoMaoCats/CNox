use super::*;
use axum::extract::{
    State,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use cnox_protocol::{Button, NotificationInput, VERSION};

const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const DEVICE_WINDOW: usize = 32;

pub async fn device(State(app): State<App>, upgrade: WebSocketUpgrade) -> Api<Response> {
    upgrade_socket(app, upgrade, true)
}

pub async fn service(State(app): State<App>, upgrade: WebSocketUpgrade) -> Api<Response> {
    upgrade_socket(app, upgrade, false)
}

fn upgrade_socket(app: App, upgrade: WebSocketUpgrade, device: bool) -> Api<Response> {
    let permit = app
        .connections
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    Ok(upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            session(app, socket, device).await;
        }))
}

struct Online {
    app: App,
    device_id: String,
    session_id: Uuid,
}

impl Drop for Online {
    fn drop(&mut self) {
        let mut online = self.app.online.lock().unwrap();
        if online.get(&self.device_id) == Some(&self.session_id) {
            online.remove(&self.device_id);
        }
    }
}

enum Actor {
    Device(Online),
    Service(String),
}

fn decode(message: Message) -> Option<Envelope> {
    let Message::Text(text) = message else {
        return None;
    };
    let envelope: Envelope = serde_json::from_str(&text).ok()?;
    (envelope.v == VERSION).then_some(envelope)
}

async fn transmit(socket: &mut WebSocket, message: Message) -> Option<()> {
    tokio::time::timeout(SEND_TIMEOUT, socket.send(message))
        .await
        .ok()?
        .ok()
}

async fn event(socket: &mut WebSocket, envelope: &Envelope) -> Option<()> {
    transmit(
        socket,
        Message::Text(serde_json::to_string(envelope).ok()?.into()),
    )
    .await
}

async fn authenticate(
    app: &App,
    socket: &mut WebSocket,
    is_device: bool,
) -> Option<(String, Actor)> {
    let auth = decode(
        tokio::time::timeout(SEND_TIMEOUT, socket.recv())
            .await
            .ok()??
            .ok()?,
    )?;
    if auth.op != "auth" || auth.seq.is_some() {
        return None;
    }
    let token = auth.data["credential"].as_str()?.to_owned();
    if token.len() > 160
        || app
            .rate("socket_auth", 300, Duration::from_secs(10))
            .is_err()
    {
        return None;
    }
    let actor = if is_device {
        let credential = token.clone();
        let name = app
            .write(move |data| {
                let name = api::device_id(data, &credential)?.to_owned();
                data.devices.get_mut(&name).unwrap().last_seen = now();
                Ok(name)
            })
            .await
            .ok()?;
        let session_id = Uuid::new_v4();
        app.online.lock().unwrap().insert(name.clone(), session_id);
        app.changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
        Actor::Device(Online {
            app: app.clone(),
            device_id: name,
            session_id,
        })
    } else {
        let key = api::scope(&app.data.read().unwrap(), &token, "notifications").ok()?;
        Actor::Service(key)
    };
    Some((token, actor))
}

async fn session(app: App, mut socket: WebSocket, is_device: bool) {
    let Some((token, actor)) = authenticate(&app, &mut socket, is_device).await else {
        event(
            &mut socket,
            &Envelope::new("auth.error", json!({"code":"UNAUTHORIZED"})),
        )
        .await;
        return;
    };
    if event(
        &mut socket,
        &Envelope::new(
            "auth.ok",
            json!({"heartbeat_seconds":app.config.heartbeat_seconds}),
        ),
    )
    .await
    .is_none()
    {
        return;
    }

    let mut changed = app.changed.subscribe();
    let mut shutdown = app.shutdown.subscribe();
    let heartbeat = Duration::from_secs(app.config.heartbeat_seconds);
    let heartbeat_timeout = Duration::from_secs(app.config.heartbeat_timeout_seconds);
    let mut heartbeat_at = tokio::time::Instant::now() + heartbeat;
    let mut ping = None;
    let mut sent = BTreeSet::new();
    let mut sent_callbacks = BTreeSet::new();
    let mut rate_start = Instant::now();
    let mut rate_count = 0;
    loop {
        if *shutdown.borrow() {
            return;
        }
        let pending = {
            let data = app.data.read().unwrap();
            match &actor {
                Actor::Device(online) => {
                    if api::device_id(&data, &token).is_err()
                        || app.online.lock().unwrap().get(&online.device_id)
                            != Some(&online.session_id)
                    {
                        return;
                    }
                    let queue = &data.devices[&online.device_id].queue;
                    sent.retain(|sequence| queue.contains_key(sequence));
                    queue
                        .iter()
                        .filter(|(seq, envelope)| {
                            !sent.contains(*seq)
                                && envelope.data["expires_at"]
                                    .as_u64()
                                    .is_none_or(|expires| expires > now())
                        })
                        .take(DEVICE_WINDOW.saturating_sub(sent.len()))
                        .map(|(_, event)| event.clone())
                        .collect::<Vec<_>>()
                }
                Actor::Service(owner) => {
                    if api::scope(&data, &token, "notifications").is_err() {
                        return;
                    }
                    sent_callbacks.retain(|name| {
                        data.callbacks.get(name).is_some_and(|callback| {
                            !callback.finished && callback.expires_at > now()
                        })
                    });
                    data.callbacks
                        .values()
                        .filter(|callback| {
                            callback.owner == *owner
                                && !callback.finished
                                && callback.expires_at > now()
                                && callback.event.data["event_id"]
                                    .as_str()
                                    .is_some_and(|name| !sent_callbacks.contains(name))
                        })
                        .take(DEVICE_WINDOW.saturating_sub(sent_callbacks.len()))
                        .map(|callback| callback.event.clone())
                        .collect()
                }
            }
        };
        for envelope in pending {
            if event(&mut socket, &envelope).await.is_none() {
                return;
            }
            if let Some(seq) = envelope.seq {
                sent.insert(seq);
            }
            if envelope.op == "notification.action"
                && let Some(name) = envelope.data["event_id"].as_str()
            {
                sent_callbacks.insert(name.to_owned());
            }
        }
        tokio::select! {
            _ = changed.changed() => {},
            _ = shutdown.changed() => return,
            _ = tokio::time::sleep_until(heartbeat_at) => {
                if ping.is_some() { return; }
                let nonce = rand::random::<[u8;8]>();
                if transmit(&mut socket,Message::Ping(nonce.to_vec().into())).await.is_none() { return; }
                ping = Some(nonce);
                heartbeat_at = tokio::time::Instant::now() + heartbeat_timeout;
            }
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return };
                if rate_start.elapsed() >= Duration::from_secs(1) { rate_start = Instant::now(); rate_count = 0; }
                rate_count += 1;
                if rate_count > 128 { return; }
                match message {
                    Message::Close(_) => return,
                    Message::Pong(payload) => {
                        if ping.is_some_and(|nonce| payload.as_ref() == nonce) {
                            ping = None;
                            heartbeat_at = tokio::time::Instant::now() + heartbeat;
                        }
                    }
                    Message::Ping(_) => {},
                    other => {
                        let Some(input) = decode(other) else {
                            event(&mut socket,&Envelope::new("error",json!({"code":"INVALID_ENVELOPE"}))).await;
                            return;
                        };
                        let credential = token.clone();
                        let op = input.op.clone();
                        let sequence = input.seq;
                        let context = if op == "notification.action" {
                            json!({"notification_id":input.data["notification_id"].as_str().filter(|s|s.len()<=128),
                                "button_id":input.data["button_id"].as_str().filter(|s|s.len()<=128)})
                        } else { Value::Null };
                        let result = match &actor {
                            Actor::Device(online) => {
                                let active = app.clone();
                                let name = online.device_id.clone();
                                let session_id = online.session_id;
                                let allowed = sequence.is_some_and(|seq| sent.contains(&seq));
                                app.write(move |data| {
                                    if active.online.lock().unwrap().get(&name) != Some(&session_id) { return Err(unauthorized()); }
                                    let device = api::device_id(data,&credential)?;
                                    device_operation(data,device,input,allowed)
                                }).await
                            }
                            Actor::Service(_) => app.write(move |data| {
                                let owner = api::scope(data,&credential,"notifications")?;
                                data.prune();
                                service_operation(data,&owner,&input)
                            }).await,
                        };
                        let mut reply = Envelope::new("result", match result {
                            Ok(data) => json!({"ok":true,"request_op":op,"result":data}),
                            Err(fault) => json!({"ok":false,"request_op":op,"error":{"code":fault.1,"message":fault.2}}),
                        });
                        if !context.is_null() { reply.data["context"] = context; }
                        reply.seq = sequence;
                        if event(&mut socket,&reply).await.is_none() { return; }
                    }
                }
            }
        }
    }
}

fn field<'a>(data: &'a Value, name: &str) -> Api<&'a str> {
    data.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 128)
        .ok_or_else(|| invalid("Invalid operation payload"))
}

fn device_operation(data: &mut Data, device: &str, input: Envelope, allowed: bool) -> Api {
    match input.op.as_str() {
        "notification.ack" | "config.ack" | "event.ack" => {
            let sequence = input.seq.ok_or_else(|| invalid("Sequence required"))?;
            if !allowed {
                return Err(conflict("Sequence was not sent in this session"));
            }
            let item = data
                .devices
                .get_mut(device)
                .unwrap()
                .queue
                .remove(&sequence)
                .ok_or_else(missing)?;
            if let Some(name) = item.data["notification_id"].as_str()
                && let Some(delivery) = data
                    .notifications
                    .get_mut(name)
                    .and_then(|item| item.targets.get_mut(device))
            {
                match item.op.as_str() {
                    "notification.deliver" | "notification.update" => delivery.delivered = true,
                    "notification.revoke" => delivery.removed = true,
                    _ => {}
                }
            }
            if item.op == "config.sync"
                && let Some(config) = item.data["service_id"]
                    .as_str()
                    .and_then(|name| data.services.get_mut(name))
                    .and_then(|service| service.enrollments.get_mut(device))
            {
                let version = item.data["config_version"].as_u64().unwrap_or(0);
                config.acknowledged = config.acknowledged.max(version.min(config.version));
            }
            Ok(json!({}))
        }
        "notification.read" | "notification.action" => {
            let name = field(&input.data, "notification_id")?;
            let item = data
                .notifications
                .get(name)
                .filter(|item| item.revoked_at.is_none() && item.expires_at > now())
                .ok_or_else(missing)?;
            let delivery = item
                .targets
                .get(device)
                .filter(|delivery| {
                    data.pools
                        .get(&delivery.pool_id)
                        .is_some_and(|pool| pool.members.contains_key(device))
                })
                .ok_or_else(missing)?;
            if input.op == "notification.read" {
                data.notifications
                    .get_mut(name)
                    .unwrap()
                    .targets
                    .get_mut(device)
                    .unwrap()
                    .read = true;
                return Ok(json!({}));
            }
            let button = field(&input.data, "button_id")?;
            let Some(Button::Callback {
                callback_id,
                data: payload,
                ..
            }) = item.input.buttons.iter().find(|item| item.id() == button)
            else {
                return Err(missing());
            };
            let event_id = format!("evt_{}", hash(&format!("{name}:{device}:{button}")));
            if let Some(callback) = data.callbacks.get(&event_id) {
                let status = if callback.finished {
                    "finished"
                } else if callback.expires_at <= now() {
                    "expired"
                } else {
                    "pending"
                };
                return Ok(json!({"event_id":event_id,"status":status}));
            }
            if data
                .callbacks
                .values()
                .filter(|callback| {
                    callback.device_id == device
                        && !callback.finished
                        && callback.expires_at > now()
                })
                .count()
                >= 64
            {
                return Err(busy());
            }
            let expires_at = item.expires_at.min(now() + 300);
            let event = Envelope::new(
                "notification.action",
                json!({"event_id":event_id,"notification_id":name,"device_id":device,
                "pool_id":delivery.pool_id,"button_id":button,"callback_id":callback_id,"data":payload,"expires_at":expires_at}),
            );
            data.callbacks.insert(
                event_id.clone(),
                model::Callback {
                    owner: item.owner.clone(),
                    device_id: device.into(),
                    expires_at,
                    event,
                    finished: false,
                },
            );
            Ok(json!({"event_id":event_id,"status":"pending","expires_at":expires_at}))
        }
        "ping" | "session.resume" => Ok(json!({})),
        _ => Err(invalid("Unknown or unsupported device operation")),
    }
}

fn service_operation(data: &mut Data, owner: &str, input: &Envelope) -> Api {
    match input.op.as_str() {
        "notification.send" => {
            let mut payload = input.data.clone();
            let idem = payload
                .as_object_mut()
                .and_then(|object| object.remove("idempotency_key"))
                .map(|value| {
                    value
                        .as_str()
                        .filter(|text| !text.is_empty() && text.len() <= 128)
                        .map(str::to_owned)
                        .ok_or_else(|| invalid("Invalid idempotency key"))
                })
                .transpose()?;
            let content: NotificationInput =
                serde_json::from_value(payload).map_err(|_| invalid("Invalid notification"))?;
            api::send(data, owner, content, idem)
        }
        "notification.action.result" => {
            let name = field(&input.data, "event_id")?;
            let callback = data
                .callbacks
                .get(name)
                .filter(|callback| callback.owner == owner)
                .ok_or_else(missing)?;
            if callback.finished {
                return Ok(json!({"status":"finished"}));
            }
            if callback.expires_at <= now() {
                return Err(conflict("Callback has expired"));
            }
            let success = input.data["ok"]
                .as_bool()
                .ok_or_else(|| invalid("Expected callback result status"))?;
            let message = input.data["message"].as_str().unwrap_or_default();
            if message.len() > 2048 {
                return Err(invalid("Callback message too long"));
            }
            let device = callback.device_id.clone();
            let notification = callback.event.data["notification_id"].clone();
            let button = callback.event.data["button_id"].clone();
            data.enqueue(
                &device,
                Envelope::new(
                    "notification.action.result",
                    json!({"event_id":name,"notification_id":notification,
                "button_id":button,"ok":success,"message":message,"created_at":now()}),
                ),
                true,
            )?;
            data.callbacks.get_mut(name).unwrap().finished = true;
            Ok(json!({"status":"finished"}))
        }
        "ping" | "session.resume" => Ok(json!({})),
        _ => Err(invalid("Unknown or unsupported service operation")),
    }
}
