mod api;
mod durable;
mod model;
mod socket;

use anyhow::{Context, Result, ensure};
use axum::serve::ListenerExt;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{any, get},
};
use clap::{Parser, Subcommand};
use cnox_protocol::{Envelope, MAX_MESSAGE};
use cnox_storage::Store;
use durable::DurableStore;
use model::{Data, Key};
use rand::Rng;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, watch};
use uuid::Uuid;

const MAX_QUEUE: usize = 1000;
const MAX_CONTROL_QUEUE: usize = 2000;
const RETAIN: u64 = 30 * 86400;

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Serve {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    KeyCreate {
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
        #[arg(long)]
        owner: String,
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "pools,notifications,management"
        )]
        scopes: Vec<String>,
    },
    KeyRevoke {
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
        #[arg(long)]
        key_id: String,
    },
    Backup {
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
        destination: PathBuf,
    },
    Restore {
        backup: PathBuf,
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
    },
    Compact {
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
    },
    Verify {
        #[arg(long, default_value = "data")]
        data_dir: PathBuf,
    },
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    bind: SocketAddr,
    public_url: String,
    data_dir: PathBuf,
    allow_insecure_local_development: bool,
    max_connections: usize,
    heartbeat_seconds: u64,
    heartbeat_timeout_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8080".parse().unwrap(),
            public_url: "https://localhost".into(),
            data_dir: "data".into(),
            allow_insecure_local_development: false,
            max_connections: 1024,
            heartbeat_seconds: 180,
            heartbeat_timeout_seconds: 45,
        }
    }
}

struct Inner {
    data: RwLock<Data>,
    store: DurableStore,
    writer: Arc<Semaphore>,
    requests: Arc<Semaphore>,
    changed: watch::Sender<u64>,
    shutdown: watch::Sender<bool>,
    config: Config,
    connections: Arc<Semaphore>,
    online: Mutex<BTreeMap<String, Uuid>>,
    admission: Mutex<BTreeMap<&'static str, (Instant, u32)>>,
}

type App = Arc<Inner>;
type Api<T = Value> = std::result::Result<T, Fault>;

#[derive(Debug)]
struct Fault(StatusCode, &'static str, &'static str);

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        (
            self.0,
            axum::Json(
                json!({"ok":false,"error":{"code":self.1,"message":self.2,"request_id":id("req")}}),
            ),
        )
            .into_response()
    }
}

fn invalid(message: &'static str) -> Fault {
    Fault(StatusCode::BAD_REQUEST, "INVALID_REQUEST", message)
}
fn missing() -> Fault {
    Fault(StatusCode::NOT_FOUND, "NOT_FOUND", "Resource unavailable")
}
fn unauthorized() -> Fault {
    Fault(
        StatusCode::UNAUTHORIZED,
        "UNAUTHORIZED",
        "Valid credentials required",
    )
}
fn forbidden() -> Fault {
    Fault(
        StatusCode::FORBIDDEN,
        "FORBIDDEN",
        "Insufficient permissions",
    )
}
fn conflict(message: &'static str) -> Fault {
    Fault(StatusCode::CONFLICT, "CONFLICT", message)
}
fn busy() -> Fault {
    Fault(
        StatusCode::SERVICE_UNAVAILABLE,
        "CAPACITY",
        "Capacity temporarily unavailable",
    )
}
fn limited() -> Fault {
    Fault(
        StatusCode::TOO_MANY_REQUESTS,
        "RATE_LIMIT",
        "Try again later",
    )
}
fn storage_error(error: impl std::fmt::Display) -> Fault {
    tracing::error!(%error, "storage operation failed");
    Fault(
        StatusCode::SERVICE_UNAVAILABLE,
        "STORAGE_ERROR",
        "Storage operation failed",
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}
fn secret() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}
fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
fn equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

impl Inner {
    async fn write<T: Send + 'static>(
        self: &Arc<Self>,
        operation: impl FnOnce(&mut Data) -> Api<T> + Send + 'static,
    ) -> Api<T> {
        let app = self.clone();
        let permit = self
            .writer
            .clone()
            .acquire_owned()
            .await
            .map_err(storage_error)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut next = app.data.read().unwrap().clone();
            let result = operation(&mut next)?;
            {
                let previous = app.data.read().unwrap();
                app.store
                    .commit(&previous, &mut next)
                    .map_err(storage_error)?;
                if next.revision == previous.revision {
                    return Ok(result);
                }
            }
            *app.data.write().unwrap() = next;
            app.changed
                .send_modify(|revision| *revision = revision.wrapping_add(1));
            Ok(result)
        })
        .await
        .map_err(storage_error)?
    }

    fn rate(&self, bucket: &'static str, limit: u32, window: Duration) -> Api<()> {
        let mut buckets = self.admission.lock().unwrap();
        let entry = buckets.entry(bucket).or_insert_with(|| (Instant::now(), 0));
        if entry.0.elapsed() >= window {
            *entry = (Instant::now(), 0);
        }
        if entry.1 >= limit {
            return Err(limited());
        }
        entry.1 += 1;
        Ok(())
    }
}

impl Data {
    fn enqueue(&mut self, device_id: &str, mut event: Envelope, control: bool) -> Api<()> {
        let device = self.devices.get_mut(device_id).ok_or_else(missing)?;
        if device.queue.len()
            >= if control {
                MAX_CONTROL_QUEUE
            } else {
                MAX_QUEUE
            }
        {
            return Err(busy());
        }
        self.sequence = self.sequence.checked_add(1).ok_or_else(busy)?;
        event.seq = Some(self.sequence);
        device.queue.insert(self.sequence, event);
        Ok(())
    }

    fn prune(&mut self) {
        let time = now();
        for device in self.devices.values_mut() {
            device.queue.retain(|_, event| {
                if matches!(
                    event.op.as_str(),
                    "notification.deliver" | "notification.update"
                ) {
                    return event.data["expires_at"]
                        .as_u64()
                        .is_some_and(|expires| expires > time);
                }
                event.data["created_at"]
                    .as_u64()
                    .is_none_or(|created| time.saturating_sub(created) <= RETAIN)
            });
        }
        self.invites
            .retain(|_, invite| invite.expires_at > time && invite.remaining > 0);
        self.notifications.retain(|_, item| {
            time.saturating_sub(item.expires_at.max(item.revoked_at.unwrap_or(0))) <= RETAIN
        });
        self.callbacks
            .retain(|_, callback| time.saturating_sub(callback.expires_at) <= RETAIN);
        for service in self.services.values_mut() {
            service
                .invites
                .retain(|_, (expires, uses)| *expires > time && *uses > 0);
        }
    }
}

async fn run(config: Config) -> Result<()> {
    ensure!(
        cnox_protocol::server_url(&config.public_url, config.allow_insecure_local_development)
            .is_some(),
        "public_url must be an HTTPS origin or explicitly enabled loopback HTTP"
    );
    ensure!(
        config.bind.ip().is_loopback()
            || !config.allow_insecure_local_development
                && std::env::var_os("CNOX_TRUST_PRIVATE_PROXY_NETWORK").as_deref()
                    == Some(std::ffi::OsStr::new("1")),
        "bind to loopback or explicitly acknowledge a private reverse proxy network"
    );
    ensure!(
        (1..=50000).contains(&config.max_connections)
            && (5..=3600).contains(&config.heartbeat_seconds)
            && (1..=300).contains(&config.heartbeat_timeout_seconds),
        "invalid connection configuration"
    );
    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    let (store, data) = DurableStore::open(&config.data_dir, false)?;
    let state = Arc::new(Inner {
        data: RwLock::new(data),
        store,
        writer: Arc::new(Semaphore::new(1)),
        requests: Arc::new(Semaphore::new(64)),
        changed: watch::channel(0).0,
        shutdown: watch::channel(false).0,
        connections: Arc::new(Semaphore::new(config.max_connections)),
        online: Default::default(),
        admission: Default::default(),
        config,
    });
    let shutdown = state.shutdown.clone();
    let router = Router::new()
        .route("/health", get(|| async { axum::Json(json!({"ok":true})) }))
        .route("/ready", get(|| async { axum::Json(json!({"ok":true})) }))
        .route("/api/v1/{*path}", any(api::handle))
        .route("/ws/v1/device", get(socket::device))
        .route("/ws/v1/service", get(socket::service))
        .fallback(|| async { missing() })
        .layer(DefaultBodyLimit::max(MAX_MESSAGE))
        .with_state(state);
    tracing::info!(bind = %listener.local_addr()?, "CNox listening");
    let listener = listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            tracing::debug!(%error, "TCP_NODELAY unavailable");
        }
    });
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown.send_replace(true);
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    match Cli::parse().command {
        Command::Serve { config } => {
            let config = match config {
                Some(path) => toml::from_str(&std::fs::read_to_string(path)?)
                    .context("invalid configuration")?,
                None => Config::default(),
            };
            run(config).await
        }
        Command::KeyCreate {
            data_dir,
            owner,
            scopes,
        } => {
            ensure!(
                !owner.is_empty() && owner.len() <= 128 && !owner.chars().any(char::is_control),
                "invalid owner"
            );
            let scopes: BTreeSet<_> = scopes.into_iter().collect();
            ensure!(
                !scopes.is_empty()
                    && scopes.iter().all(|scope| matches!(
                        scope.as_str(),
                        "pools" | "notifications" | "management"
                    )),
                "invalid scope"
            );
            let (store, mut data) = DurableStore::open(data_dir, false)?;
            let key_id = id("key");
            let key = format!("{key_id}.{}", secret());
            data.keys
                .insert(format!("{key_id}.{}", hash(&key)), Key { owner, scopes });
            store.checkpoint(&data)?;
            println!("{}", json!({"key_id":key_id,"api_key":key}));
            Ok(())
        }
        Command::KeyRevoke { data_dir, key_id } => {
            let (store, mut data) = DurableStore::open(data_dir, false)?;
            ensure!(
                key_id.starts_with("key_") && key_id.len() == 36,
                "invalid key ID"
            );
            let before = data.keys.len();
            data.keys
                .retain(|key, _| !key.starts_with(&format!("{key_id}.")));
            ensure!(before != data.keys.len(), "key not found");
            store.checkpoint(&data)
        }
        Command::Backup {
            data_dir,
            destination,
        } => {
            let (_, data) = DurableStore::open(data_dir, true)?;
            Store::open(destination)?.initialize(&data)?;
            Ok(())
        }
        Command::Restore { backup, data_dir } => {
            let (_, data) = DurableStore::open(backup, true)?;
            Store::open(data_dir)?.initialize(&data)?;
            Ok(())
        }
        Command::Compact { data_dir } => {
            let (store, mut data) = DurableStore::open(data_dir, true)?;
            data.prune();
            store.checkpoint(&data)
        }
        Command::Verify { data_dir } => {
            let _ = DurableStore::open(data_dir, true)?;
            println!("Snapshot verified");
            Ok(())
        }
    }
}
