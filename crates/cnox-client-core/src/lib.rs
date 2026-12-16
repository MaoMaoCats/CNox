use anyhow::{Context, Result, bail, ensure};
use cnox_protocol::{Button, Envelope, Platform, Priority, VERSION};
use cnox_sdk::{Cnox, HttpMethod, Socket, resource};
use cnox_storage::Store;
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

const MAX_HISTORY: usize = 1000;
const RETENTION: u64 = 30 * 86400;

#[derive(Default, Deserialize, Serialize)]
struct Local {
    device_id: String,
    credential: String,
    server: String,
    watermark: u64,
    history: BTreeMap<String, Notice>,
    managed: BTreeMap<String, Value>,
    muted: BTreeSet<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Notice {
    pub notification_id: String,
    pub pool_id: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub content: Content,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub actions: BTreeMap<String, Value>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Content {
    pub title: String,
    pub description: String,
    pub buttons: Vec<Button>,
    pub silent: bool,
    #[serde(default)]
    pub priority: Priority,
}

pub enum UserEvent {
    Action {
        notification_id: String,
        button_id: String,
    },
    Read(String),
}

#[allow(async_fn_in_trait)]
pub trait Native {
    async fn show(&mut self, notice: &Notice) -> Result<()>;
    async fn remove(&mut self, id: &str) -> Result<()>;
    async fn open_url(&mut self, url: &str) -> Result<()>;
    async fn view_text(&mut self, text: &str) -> Result<()>;
    fn status(&mut self, status: &str);
    fn history_changed(&mut self, _: &Client) {}
}

pub struct Client {
    store: Store,
    local: Local,
    insecure_local: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Client {
    pub fn open(path: impl AsRef<Path>, insecure_local: bool) -> Result<Self> {
        let store = Store::open(path)?;
        let local = store.load()?;
        Ok(Self {
            store,
            local,
            insecure_local,
        })
    }

    pub fn identity(&self) -> (&str, &str) {
        (&self.local.server, &self.local.device_id)
    }

    pub async fn register(&mut self, server: &str, name: &str, platform: Platform) -> Result<()> {
        ensure!(
            self.local.credential.is_empty(),
            "This data directory is already registered"
        );
        let origin =
            cnox_protocol::server_url(server, self.insecure_local).context("Invalid server URL")?;
        let sdk = Cnox::new(origin.as_str(), None, self.insecure_local)?;
        let result = sdk.request(HttpMethod::POST,"/api/v1/devices/register",
            Some(&json!({"name":name,"platform":platform,"version":env!("CARGO_PKG_VERSION"),"capabilities":["notifications","actions"]})),None).await?;
        self.local.device_id = required(&result, "device_id")?.to_owned();
        self.local.credential = required(&result, "credential")?.to_owned();
        self.local.server = origin.to_string();
        self.store.save(&self.local)
    }

    pub fn sdk(&self) -> Result<Cnox> {
        ensure!(
            !self.local.credential.is_empty(),
            "Register this device first"
        );
        Cnox::new(
            &self.local.server,
            Some(self.local.credential.clone()),
            self.insecure_local,
        )
    }

    pub async fn invite(&self, input: &str, accept: bool) -> Result<Value> {
        let (enrollment, token) = if input.starts_with("cnox:") {
            let url = Url::parse(input).context("Invalid invitation link")?;
            let host = url.host_str().context("Missing invitation type")?;
            ensure!(
                url.scheme() == "cnox"
                    && matches!(host, "join" | "enroll")
                    && url.path().is_empty()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_none()
                    && url.fragment().is_none(),
                "Invalid invitation link"
            );
            let mut parameters = BTreeMap::new();
            for (key, value) in url.query_pairs() {
                ensure!(
                    matches!(key.as_ref(), "v" | "server" | "invite")
                        && parameters.insert(key, value).is_none(),
                    "Invalid invitation arguments"
                );
            }
            ensure!(
                parameters.get("v").is_some_and(|value| value == "1"),
                "Unsupported invitation version"
            );
            let origin = parameters
                .get("server")
                .and_then(|value| cnox_protocol::server_url(value, self.insecure_local))
                .context("Invalid invitation origin")?;
            ensure!(
                origin.as_str() == self.local.server,
                "Invitation is for a different server"
            );
            (
                host == "enroll",
                parameters
                    .get("invite")
                    .context("Missing invitation code")?
                    .to_string(),
            )
        } else {
            (false, input.to_owned())
        };
        let endpoint = match (enrollment, accept) {
            (false, false) => "/api/v1/pools/preview",
            (false, true) => "/api/v1/pools/join",
            (true, false) => "/api/v1/management/preview",
            (true, true) => "/api/v1/management/enroll",
        };
        self.sdk()?
            .request(
                HttpMethod::POST,
                endpoint,
                Some(&json!({"invite":token})),
                None,
            )
            .await
    }

    pub async fn profile(&self) -> Result<Value> {
        let sdk = self.sdk()?;
        let path = resource("devices", &self.local.device_id, &[]);
        let mut result = sdk
            .request(HttpMethod::GET, &format!("{path}?limit=100"), None, None)
            .await?;
        let mut cursor = result["next"].as_str().map(str::to_owned);
        while let Some(previous) = cursor {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("limit", "100")
                .append_pair("after", &previous)
                .finish();
            let page = sdk
                .request(HttpMethod::GET, &format!("{path}?{query}"), None, None)
                .await?;
            let next = page["next"].as_str().map(str::to_owned);
            ensure!(
                next.as_ref().is_none_or(|next| next > &previous),
                "Invalid membership cursor"
            );
            let memberships = result["pools"]
                .as_array_mut()
                .context("Missing pool list")?;
            memberships.extend(
                page["pools"]
                    .as_array()
                    .context("Missing pool list")?
                    .iter()
                    .cloned(),
            );
            cursor = next;
        }
        result["next"] = Value::Null;
        Ok(result)
    }

    pub async fn rename(&self, name: &str) -> Result<Value> {
        self.sdk()?
            .request(
                HttpMethod::PATCH,
                &resource("devices", &self.local.device_id, &[]),
                Some(&json!({"name":name})),
                None,
            )
            .await
    }

    pub async fn rotate(&mut self) -> Result<()> {
        let reply = self
            .sdk()?
            .request(
                HttpMethod::PATCH,
                &resource("devices", &self.local.device_id, &[]),
                Some(&json!({"rotate_credential":true})),
                None,
            )
            .await?;
        self.local.credential = required(&reply, "credential")?.to_owned();
        self.store.save(&self.local)
    }

    pub async fn leave(&self, pool: &str) -> Result<Value> {
        self.sdk()?
            .request(
                HttpMethod::POST,
                &resource("pools", pool, &["leave"]),
                None,
                None,
            )
            .await
    }

    pub fn history(&self) -> Vec<Notice> {
        let mut notices: Vec<_> = self
            .local
            .history
            .values()
            .filter(|notice| now().saturating_sub(notice.created_at) <= RETENTION)
            .cloned()
            .collect();
        for notice in &mut notices {
            for state in notice.actions.values_mut() {
                if (state["status"] == "pending"
                    && state["expires_at"]
                        .as_u64()
                        .is_some_and(|time| time <= now()))
                    || (state["status"] == "queued" && notice.expires_at <= now())
                {
                    state["status"] = json!("expired");
                }
            }
        }
        notices.sort_by_key(|notice| std::cmp::Reverse(notice.created_at));
        notices
    }

    pub fn is_muted(&self, pool: &str) -> bool {
        self.local.muted.contains(pool)
    }

    pub fn mute(&mut self, pool: &str, mute: bool) -> Result<()> {
        if mute {
            self.local.muted.insert(pool.to_owned());
        } else {
            self.local.muted.remove(pool);
        }
        self.store.save(&self.local)
    }

    pub fn clear(&mut self) -> Result<()> {
        self.local.history.clear();
        self.store.save(&self.local)
    }

    pub async fn run(
        &mut self,
        native: &mut impl Native,
        actions: &mut mpsc::Receiver<UserEvent>,
    ) -> Result<()> {
        let sdk = self.sdk()?;
        let mut delay = 1;
        loop {
            native.status(if delay == 1 {
                "Connecting"
            } else {
                "Reconnecting"
            });
            match tokio::time::timeout(Duration::from_secs(20), connect(&sdk)).await {
                Ok(Ok((mut socket, heartbeat))) => {
                    native.status("Connected");
                    let connected = std::time::Instant::now();
                    if let Err(error) = self.session(&mut socket, heartbeat, native, actions).await
                    {
                        native.status(&format!("Offline ({error})"));
                    }
                    if connected.elapsed() > Duration::from_secs(30) {
                        delay = 1;
                    }
                }
                Ok(Err(error)) if error.to_string() == "Authentication Failed" => {
                    native.status("Authentication Failed");
                    return Err(error);
                }
                _ => native.status("Offline"),
            }
            let jitter = rand::rng().random_range(0..=delay * 250);
            let wait = tokio::time::sleep(Duration::from_millis(delay * 750 + jitter));
            tokio::pin!(wait);
            let mut actions_open = true;
            loop {
                tokio::select! {
                    _ = &mut wait => break,
                    action = actions.recv(), if actions_open => match action {
                        Some(action) => match self.prepare_action(action,native).await {
                            Ok(_) => native.history_changed(self),
                            Err(error) => native.status(&format!("Offline ({error})")),
                        },
                        None => actions_open = false,
                    },
                }
            }
            delay = (delay * 2).min(120);
        }
    }

    async fn session(
        &mut self,
        socket: &mut Socket,
        heartbeat: u64,
        native: &mut impl Native,
        actions: &mut mpsc::Receiver<UserEvent>,
    ) -> Result<()> {
        // The server deduplicates a callback by notification, device and button.
        for notice in self
            .local
            .history
            .values()
            .filter(|notice| notice.expires_at > now())
        {
            for (button, state) in &notice.actions {
                if state["status"] == "queued" {
                    send(socket, &callback_request(&notice.notification_id, button)).await?;
                }
            }
        }
        let mut actions_open = true;
        loop {
            tokio::select! {
                message = tokio::time::timeout(Duration::from_secs(heartbeat+75),socket.next()) => {
                    let message = message.context("Server heartbeat timed out")?.context("Connection ended")??;
                    match message {
                        Message::Text(text) => {
                            let event: Envelope = serde_json::from_str(&text)?;
                            ensure!(event.v == VERSION,"Unsupported protocol");
                            if let Some(seq) = event.seq.filter(|_| event.op != "result") {
                                self.apply(seq,event,native).await?;
                                native.history_changed(self);
                                let mut ack = Envelope::new("event.ack",Value::Null);
                                ack.seq = Some(seq);
                                send(socket,&ack).await?;
                            } else if event.op == "result" && event.data["request_op"] == "notification.action" {
                                self.callback_receipt(&event.data)?;
                                native.history_changed(self);
                            }
                        }
                        Message::Ping(_) => { socket.flush().await?; }
                        Message::Close(_) => bail!("Connection closed"),
                        _ => {}
                    }
                }
                action = actions.recv(), if actions_open => {
                    match action {
                        Some(action) => {
                            match self.prepare_action(action,native).await {
                                Ok(Some((notification,callback))) => {
                                    native.history_changed(self);
                                    send(socket,&Envelope::new("notification.read",json!({"notification_id":notification}))).await?;
                                    if let Some(button) = callback {
                                        send(socket,&callback_request(&notification,&button)).await?;
                                    }
                                }
                                Ok(None) => {}
                                Err(error) => native.status(&format!("Connected ({error})")),
                            }
                        }
                        None => actions_open = false,
                    }
                }
            }
        }
    }

    async fn apply(&mut self, seq: u64, event: Envelope, native: &mut impl Native) -> Result<()> {
        if seq <= self.local.watermark {
            return Ok(());
        }
        self.local
            .history
            .retain(|_, notice| now().saturating_sub(notice.created_at) <= RETENTION);
        match event.op.as_str() {
            "notification.deliver" | "notification.update" => {
                let mut notice: Notice = serde_json::from_value(event.data)?;
                if notice.expires_at > now() {
                    if let Some(previous) = self.local.history.get(&notice.notification_id) {
                        notice.read = previous.read;
                        notice.actions.clone_from(&previous.actions);
                    }
                    if !notice.content.silent && !self.local.muted.contains(&notice.pool_id) {
                        native.show(&notice).await?;
                    }
                    if self.local.history.len() >= MAX_HISTORY
                        && !self.local.history.contains_key(&notice.notification_id)
                        && let Some(id) = self
                            .local
                            .history
                            .iter()
                            .min_by_key(|(_, notice)| notice.created_at)
                            .map(|(id, _)| id.clone())
                    {
                        native.remove(&id).await?;
                        self.local.history.remove(&id);
                    }
                    self.local
                        .history
                        .insert(notice.notification_id.clone(), notice);
                }
            }
            "notification.revoke" => {
                let id = required(&event.data, "notification_id")?;
                native.remove(id).await?;
                self.local.history.remove(id);
            }
            "pool.disconnected" => {
                let pool = required(&event.data, "pool_id")?;
                for (id, notice) in &self.local.history {
                    if notice.pool_id == pool {
                        native.remove(id).await?;
                    }
                }
                self.local
                    .history
                    .retain(|_, notice| notice.pool_id != pool);
                for service in self.local.managed.values_mut() {
                    if let Some(pools) = service["pools"].as_object_mut() {
                        pools.remove(pool);
                    }
                }
            }
            "config.sync" => {
                let service = required(&event.data, "service_id")?.to_owned();
                let configuration = self
                    .local
                    .managed
                    .entry(service)
                    .or_insert_with(|| json!({"pools":{}}));
                if !configuration["pools"].is_object() {
                    configuration["pools"] = json!({});
                }
                let pools = configuration["pools"].as_object_mut().unwrap();
                let removed = event.data["removed"]
                    .as_array()
                    .context("Missing removed pools")?;
                for pool in removed {
                    if let Some(pool) = pool.as_str() {
                        pools.remove(pool);
                    }
                }
                let added = event.data["added"]
                    .as_array()
                    .context("Missing added pools")?;
                for pool in added {
                    pools.insert(required(pool, "pool_id")?.to_owned(), pool.clone());
                }
                configuration["config_version"] = event.data["config_version"].clone();
                configuration["groups"] = event.data["groups"].clone();
            }
            "config.revoked" => {
                self.local
                    .managed
                    .remove(required(&event.data, "service_id")?);
            }
            "notification.action.result" => {
                if let Some(notice) = self
                    .local
                    .history
                    .get_mut(required(&event.data, "notification_id")?)
                {
                    let button = required(&event.data, "button_id")?.to_owned();
                    let mut receipt = event.data;
                    receipt["status"] = json!(if receipt["ok"] == true {
                        "successful"
                    } else {
                        "failed"
                    });
                    notice.actions.insert(button, receipt);
                }
            }
            _ => bail!("Unsupported server event"),
        }
        let previous = self.local.watermark;
        self.local.watermark = seq;
        if let Err(error) = self.store.save(&self.local) {
            self.local.watermark = previous;
            return Err(error);
        }
        Ok(())
    }

    async fn prepare_action(
        &mut self,
        action: UserEvent,
        native: &mut impl Native,
    ) -> Result<Option<(String, Option<String>)>> {
        let (notification_id, button_id) = match action {
            UserEvent::Read(id) => (id, None),
            UserEvent::Action {
                notification_id,
                button_id,
            } => (notification_id, Some(button_id)),
        };
        let queued = self
            .local
            .history
            .values()
            .filter(|notice| notice.expires_at > now())
            .flat_map(|notice| notice.actions.values())
            .filter(|state| state["status"] == "queued")
            .count();
        let Some(notice) = self
            .local
            .history
            .get_mut(&notification_id)
            .filter(|notice| button_id.is_none() || notice.expires_at > now())
        else {
            return Ok(None);
        };
        let mut callback = None;
        if let Some(button_id) = button_id {
            let Some(button) = notice
                .content
                .buttons
                .iter()
                .find(|button| button.id() == button_id)
            else {
                return Ok(None);
            };
            match button {
                Button::Link { url, .. } if cnox_protocol::web_url(url) => {
                    native.open_url(url).await?
                }
                Button::ViewText { content, .. } => native.view_text(content).await?,
                Button::Callback { id, .. } => {
                    callback = Some(id.clone());
                }
                _ => return Ok(None),
            }
        }
        if let Some(button) = &callback {
            if notice.actions.contains_key(button) {
                return Ok(None);
            }
            ensure!(queued < 32, "Too many pending actions");
            notice
                .actions
                .insert(button.clone(), json!({"status":"queued"}));
        }
        let was_read = notice.read;
        notice.read = true;
        if let Err(error) = self.store.save(&self.local) {
            let notice = self.local.history.get_mut(&notification_id).unwrap();
            notice.read = was_read;
            if let Some(button) = &callback {
                notice.actions.remove(button);
            }
            return Err(error);
        }
        Ok(Some((notification_id, callback)))
    }

    fn callback_receipt(&mut self, receipt: &Value) -> Result<()> {
        let (Some(notification), Some(button)) = (
            receipt["context"]["notification_id"].as_str(),
            receipt["context"]["button_id"].as_str(),
        ) else {
            return Ok(());
        };
        let Some(state) = self
            .local
            .history
            .get_mut(notification)
            .and_then(|notice| notice.actions.get_mut(button))
            .filter(|state| state["status"] == "queued")
        else {
            return Ok(());
        };
        if receipt["ok"] == true {
            *state = receipt["result"].clone();
        } else {
            *state = json!({"status":"failed","error":receipt["error"]});
        }
        self.store.save(&self.local)
    }
}

fn callback_request(notification_id: &str, button_id: &str) -> Envelope {
    Envelope::new(
        "notification.action",
        json!({"notification_id":notification_id,"button_id":button_id}),
    )
}

fn required<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .with_context(|| format!("Missing {field}"))
}

async fn send(socket: &mut Socket, event: &Envelope) -> Result<()> {
    tokio::time::timeout(
        Duration::from_secs(10),
        socket.send(Message::Text(serde_json::to_string(event)?.into())),
    )
    .await??;
    Ok(())
}

async fn connect(sdk: &Cnox) -> Result<(Socket, u64)> {
    let mut socket = sdk.websocket(false).await?;
    send(&mut socket, &sdk.authentication()?).await?;
    let message = socket
        .next()
        .await
        .context("No server authentication response")??;
    let envelope: Envelope = serde_json::from_str(message.to_text()?)?;
    ensure!(
        envelope.op == "auth.ok" && envelope.v == VERSION,
        "Authentication Failed"
    );
    let heartbeat = envelope.data["heartbeat_seconds"]
        .as_u64()
        .unwrap_or(180)
        .clamp(5, 3600);
    Ok((socket, heartbeat))
}

#[cfg(feature = "desktop")]
pub mod desktop;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Desktop {
        shown: Vec<String>,
        removed: Vec<String>,
    }

    impl Native for Desktop {
        async fn show(&mut self, notice: &Notice) -> Result<()> {
            self.shown.push(notice.notification_id.clone());
            Ok(())
        }
        async fn remove(&mut self, id: &str) -> Result<()> {
            self.removed.push(id.to_owned());
            Ok(())
        }
        async fn open_url(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        async fn view_text(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn status(&mut self, _: &str) {}
    }

    #[tokio::test]
    async fn persisted_watermark_blocks_redisplay_after_revocation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut client = Client::open(directory.path(), true)?;
        let mut desktop = Desktop::default();
        let deliver = Envelope::new(
            "notification.deliver",
            json!({
                "notification_id":"ntf_a","pool_id":"pool_a","created_at":now(),"expires_at":now()+60,
                "content":{"title":"Example","description":"","buttons":[],"silent":false}
            }),
        );
        client.apply(7, deliver.clone(), &mut desktop).await?;
        assert_eq!(client.history().len(), 1);
        client
            .apply(
                8,
                Envelope::new("notification.revoke", json!({"notification_id":"ntf_a"})),
                &mut desktop,
            )
            .await?;
        assert!(client.history().is_empty());
        drop(client);

        let mut client = Client::open(directory.path(), true)?;
        client.apply(7, deliver, &mut desktop).await?;
        assert!(client.history().is_empty());
        assert_eq!(desktop.shown, ["ntf_a"]);
        assert_eq!(desktop.removed, ["ntf_a"]);
        Ok(())
    }

    #[tokio::test]
    async fn managed_configuration_merges_pool_deltas() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut client = Client::open(directory.path(), true)?;
        let mut desktop = Desktop::default();
        client.apply(1,Envelope::new("config.sync",json!({
            "service_id":"svc_a","config_version":1,"added":[{"pool_id":"pool_a","name":"First"}],"removed":[],"groups":["ops"]
        })),&mut desktop).await?;
        client.apply(2,Envelope::new("config.sync",json!({
            "service_id":"svc_a","config_version":2,"added":[{"pool_id":"pool_b","name":"Second"}],"removed":[],"groups":["ops"]
        })),&mut desktop).await?;
        assert_eq!(
            client.local.managed["svc_a"]["pools"]
                .as_object()
                .unwrap()
                .len(),
            2
        );
        client
            .apply(
                3,
                Envelope::new("pool.disconnected", json!({"pool_id":"pool_a"})),
                &mut desktop,
            )
            .await?;
        assert!(client.local.managed["svc_a"]["pools"]["pool_a"].is_null());
        assert_eq!(
            client.local.managed["svc_a"]["pools"]["pool_b"]["name"],
            "Second"
        );
        Ok(())
    }
}
