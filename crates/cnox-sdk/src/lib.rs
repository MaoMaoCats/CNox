use anyhow::{Context, Result, bail, ensure};
use cnox_protocol::{Envelope, MAX_MESSAGE, NotificationInput, server_url};
use reqwest::{Client, Method};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::protocol::WebSocketConfig};
use url::Url;

pub struct Cnox {
    origin: Url,
    http: Client,
    credential: Option<String>,
}

impl Cnox {
    pub fn new(origin: &str, credential: Option<String>, insecure_local: bool) -> Result<Self> {
        let origin = server_url(origin, insecure_local)
            .context("Expected an HTTPS server origin or explicitly enabled loopback HTTP")?;
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()?;
        Ok(Self {
            origin,
            http,
            credential,
        })
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        key: Option<&str>,
    ) -> Result<Value> {
        ensure!(
            path.starts_with('/') && !path.starts_with("//") && !path.contains('\\'),
            "Invalid API path"
        );
        let url = self.origin.join(path)?;
        ensure!(
            url.origin() == self.origin.origin(),
            "API path changed server origin"
        );
        let mut request = self.http.request(method, url);
        if let Some(token) = &self.credential {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        if let Some(key) = key {
            request = request.header("idempotency-key", key);
        }
        let response = request.send().await?;
        let status = response.status();
        let result: Value = response.json().await?;
        if !status.is_success() {
            bail!(
                "CNox HTTP {status}: {} ({})",
                result["error"]["code"].as_str().unwrap_or("HTTP_ERROR"),
                result["error"]["request_id"]
                    .as_str()
                    .unwrap_or("no request ID")
            );
        }
        Ok(result)
    }

    pub async fn create_pool(&self, name: &str, description: &str) -> Result<Value> {
        self.request(
            Method::POST,
            "/api/v1/pools",
            Some(&json!({"name":name,"description":description})),
            None,
        )
        .await
    }
    pub async fn invite(&self, pool: &str, expires_in: u64, max_uses: u32) -> Result<Value> {
        self.request(
            Method::POST,
            &resource("pools", pool, &["invites"]),
            Some(&json!({"expires_in":expires_in,"max_uses":max_uses})),
            None,
        )
        .await
    }
    pub async fn devices(&self, pool: &str) -> Result<Value> {
        self.request(
            Method::GET,
            &resource("pools", pool, &["devices"]),
            None,
            None,
        )
        .await
    }
    pub async fn send(&self, notification: &NotificationInput, key: Option<&str>) -> Result<Value> {
        self.request(
            Method::POST,
            "/api/v1/notifications",
            Some(&serde_json::to_value(notification)?),
            key,
        )
        .await
    }
    pub async fn update_notification(&self, id: &str, fields: &impl Serialize) -> Result<Value> {
        self.request(
            Method::PATCH,
            &resource("notifications", id, &[]),
            Some(&serde_json::to_value(fields)?),
            None,
        )
        .await
    }
    pub async fn revoke(&self, id: &str) -> Result<Value> {
        self.request(
            Method::DELETE,
            &resource("notifications", id, &[]),
            None,
            None,
        )
        .await
    }
    pub async fn disconnect(&self, pool: &str, device: &str, reason: &str) -> Result<Value> {
        self.request(
            Method::DELETE,
            &resource("pools", pool, &["devices", device]),
            Some(&json!({"reason":reason})),
            None,
        )
        .await
    }
    pub async fn management_config(
        &self,
        service: &str,
        device: &str,
        config: &impl Serialize,
    ) -> Result<Value> {
        self.request(
            Method::PUT,
            &resource(
                "management/services",
                service,
                &["devices", device, "config"],
            ),
            Some(&serde_json::to_value(config)?),
            None,
        )
        .await
    }

    pub fn authentication(&self) -> Result<Envelope> {
        let token = self
            .credential
            .as_deref()
            .context("WebSocket requires a credential")?;
        Ok(Envelope::new("auth", json!({"credential":token})))
    }

    pub async fn websocket(&self, service: bool) -> Result<Socket> {
        let mut endpoint = self.origin.join(if service {
            "/ws/v1/service"
        } else {
            "/ws/v1/device"
        })?;
        let scheme = if endpoint.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        endpoint
            .set_scheme(scheme)
            .map_err(|_| anyhow::anyhow!("Invalid WebSocket scheme"))?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) =
            tokio_tungstenite::connect_async_with_config(endpoint.as_str(), Some(config), true)
                .await?;
        Ok(socket)
    }
}

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub fn resource(namespace: &str, id: &str, tail: &[&str]) -> String {
    let mut url = Url::parse("https://invalid.example/api/v1/").unwrap();
    {
        let mut segments = url.path_segments_mut().unwrap();
        segments.pop_if_empty();
        segments.extend(namespace.split('/')).push(id).extend(tail);
    }
    url.path().to_owned()
}

pub use reqwest::Method as HttpMethod;
