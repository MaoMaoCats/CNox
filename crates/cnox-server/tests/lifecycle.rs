use anyhow::{Context, Result, ensure};
use cnox_protocol::{Envelope, VERSION};
use cnox_sdk::{Cnox, HttpMethod, Socket};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::Message;

const BINARY: &str = env!("CARGO_BIN_EXE_cnox-server");

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn serve(root: &Path, origin: &str) -> Result<Server> {
    let config = root.join("test.toml");
    let address = origin.strip_prefix("http://").unwrap();
    let data = serde_json::to_string(
        root.join("data")
            .to_str()
            .context("Temp path was not UTF-8")?,
    )?;
    std::fs::write(
        &config,
        format!(
            "bind = \"{address}\"\npublic_url = \"{origin}\"\ndata_dir = {data}\nallow_insecure_local_development = true\nheartbeat_seconds = 5\n"
        ),
    )?;
    let mut child = Server(
        Command::new(BINARY)
            .args(["serve", "--config"])
            .arg(config)
            .stdout(Stdio::null())
            .spawn()?,
    );
    let sdk = Cnox::new(origin, None, true)?;
    for _ in 0..100 {
        ensure!(child.0.try_wait()?.is_none(), "Server exited early");
        if sdk
            .request(HttpMethod::GET, "/health", None, None)
            .await
            .is_ok()
        {
            return Ok(child);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("Timed out waiting for server")
}

fn key(root: &Path, owner: &str, scopes: &str) -> Result<String> {
    let output = Command::new(BINARY)
        .args(["key-create", "--data-dir"])
        .arg(root.join("data"))
        .args(["--owner", owner, "--scopes", scopes])
        .output()?;
    ensure!(output.status.success(), "Unable to create test API key");
    Ok(serde_json::from_slice::<Value>(&output.stdout)?["api_key"]
        .as_str()
        .context("Missing key")?
        .into())
}

async fn post(sdk: &Cnox, path: &str, input: Value) -> Result<Value> {
    sdk.request(HttpMethod::POST, path, Some(&input), None)
        .await
}

async fn put(sdk: &Cnox, path: &str, input: Value) -> Result<Value> {
    sdk.request(HttpMethod::PUT, path, Some(&input), None).await
}

async fn register(sdk: &Cnox, origin: &str, name: &str) -> Result<(String, Cnox)> {
    let reply = post(
        sdk,
        "/api/v1/devices/register",
        json!({"name":name,"platform":"linux"}),
    )
    .await?;
    Ok((
        value(&reply, "device_id").into(),
        Cnox::new(origin, Some(value(&reply, "credential").into()), true)?,
    ))
}

fn value<'a>(json: &'a Value, name: &str) -> &'a str {
    json[name].as_str().unwrap()
}

async fn send(socket: &mut Socket, envelope: Envelope) -> Result<()> {
    socket
        .send(Message::Text(serde_json::to_string(&envelope)?.into()))
        .await?;
    Ok(())
}

async fn next(socket: &mut Socket) -> Result<Envelope> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match socket.next().await.context("Socket ended")?? {
                Message::Text(text) => {
                    let event: Envelope = serde_json::from_str(&text)?;
                    assert_eq!(event.v, VERSION);
                    return Ok(event);
                }
                Message::Ping(_) => socket.flush().await?,
                message => anyhow::bail!("Unexpected socket frame {message:?}"),
            }
        }
    })
    .await?
}

async fn expect(socket: &mut Socket, operation: &str) -> Result<Envelope> {
    let message = next(socket).await?;
    assert_eq!(message.op, operation, "{}", message.data);
    Ok(message)
}

async fn connect(sdk: &Cnox, service: bool) -> Result<Socket> {
    let mut socket = sdk.websocket(service).await?;
    send(&mut socket, sdk.authentication()?).await?;
    expect(&mut socket, "auth.ok").await?;
    Ok(socket)
}

async fn ack(socket: &mut Socket, envelope: Envelope) -> Result<()> {
    let mut ack = Envelope::new("event.ack", Value::Null);
    ack.seq = Some(envelope.seq.context("Missing sequence")?);
    send(socket, ack).await?;
    assert_eq!(expect(socket, "result").await?.data["ok"], true);
    Ok(())
}

#[tokio::test]
async fn durable_lifecycle_and_isolation() -> Result<()> {
    let temp = TempDir::new()?;
    let origin = format!("http://{}", TcpListener::bind("127.0.0.1:0")?.local_addr()?);
    let anonymous = Cnox::new(&origin, None, true)?;
    let admin = Cnox::new(
        &origin,
        Some(key(
            temp.path(),
            "payments",
            "pools,notifications,management",
        )?),
        true,
    )?;
    let foreign = Cnox::new(
        &origin,
        Some(key(
            temp.path(),
            "unrelated",
            "pools,notifications,management",
        )?),
        true,
    )?;
    let limited = Cnox::new(
        &origin,
        Some(key(temp.path(), "payments", "notifications")?),
        true,
    )?;
    let server = serve(temp.path(), &origin).await?;

    let pool = post(
        &admin,
        "/api/v1/pools",
        json!({"name":"Gateway","invite":{"max_uses":2}}),
    )
    .await?;
    let pool_id = value(&pool, "pool_id");
    let code = value(&pool, "invite_id");
    assert!(pool["qr_svg"].as_str().unwrap().contains("<svg"));
    assert!(anonymous.create_pool("unauthorized", "").await.is_err());
    assert!(limited.create_pool("unauthorized", "").await.is_err());
    assert!(foreign.devices(pool_id).await.is_err());
    let (phone_id, phone) = register(&anonymous, &origin, "Phone").await?;
    let (_desktop_id, desktop) = register(&anonymous, &origin, "Desktop").await?;
    let (_, outsider) = register(&anonymous, &origin, "Outside").await?;
    let preview = post(&phone, "/api/v1/pools/preview", json!({"invite":code})).await?;
    assert_eq!(preview["pool"]["provider"], "payments");
    let invitation = url::Url::parse(value(&pool, "invite_uri"))?;
    let strong = invitation
        .query_pairs()
        .find(|(name, _)| name == "invite")
        .unwrap()
        .1;
    post(&phone, "/api/v1/pools/join", json!({"invite":strong})).await?;
    post(&desktop, "/api/v1/pools/join", json!({"invite":code})).await?;
    assert!(
        post(&outsider, "/api/v1/pools/join", json!({"invite":code}))
            .await
            .is_err()
    );
    assert_eq!(
        admin.devices(pool_id).await?["devices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let mut phone_socket = connect(&phone, false).await?;
    let invalid_target = json!({"pool_id":pool_id,"title":"Forbidden","targets":{"type":"devices","device_ids":["unsubscribed"]}});
    assert!(
        post(&admin, "/api/v1/notifications", invalid_target)
            .await
            .is_err()
    );
    let notification = json!({"pool_id":pool_id,"title":"Gateway offline","buttons":[
        {"type":"callback","id":"retry","text":"Retry","callback_id":"gateway-retry","data":{"gateway":7}},
        {"type":"view_text","id":"details","text":"Details","content":"Timeout"}]});
    let started = Instant::now();
    let first = admin
        .request(
            HttpMethod::POST,
            "/api/v1/notifications",
            Some(&notification),
            Some("test-idempotency"),
        )
        .await?;
    let notice = expect(&mut phone_socket, "notification.deliver").await?;
    eprintln!(
        "First online delivery on loopback: {:.2} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let notification_id = value(&first, "notification_id");
    assert_eq!(notice.data["notification_id"], notification_id);
    assert_eq!(first["target_count"], 2);
    let duplicate = admin
        .request(
            HttpMethod::POST,
            "/api/v1/notifications",
            Some(&notification),
            Some("test-idempotency"),
        )
        .await?;
    assert_eq!(first, duplicate);
    ack(&mut phone_socket, notice).await?;

    let mut service = connect(&admin, true).await?;
    let action = Envelope::new(
        "notification.action",
        json!({"notification_id":notification_id,"button_id":"retry","data":{"gateway":99}}),
    );
    send(&mut phone_socket, action.clone()).await?;
    let receipt = expect(&mut phone_socket, "result").await?;
    let callback = expect(&mut service, "notification.action").await?;
    let callback_id = value(&callback.data, "event_id");
    assert_eq!(receipt.data["result"]["event_id"], callback_id);
    assert_eq!(callback.data["data"]["gateway"], 7);
    let mut foreign_socket = connect(&foreign, true).await?;
    let answer = Envelope::new(
        "notification.action.result",
        json!({"event_id":callback_id,"ok":true,"message":"Retry started"}),
    );
    send(&mut foreign_socket, answer.clone()).await?;
    assert_eq!(
        expect(&mut foreign_socket, "result").await?.data["ok"],
        false
    );
    send(&mut service, answer.clone()).await?;
    assert_eq!(expect(&mut service, "result").await?.data["ok"], true);
    let callback_result = expect(&mut phone_socket, "notification.action.result").await?;
    ack(&mut phone_socket, callback_result).await?;
    send(&mut service, answer).await?;
    assert_eq!(expect(&mut service, "result").await?.data["ok"], true);
    send(&mut phone_socket, action).await?;
    assert_eq!(
        expect(&mut phone_socket, "result").await?.data["result"]["status"],
        "finished"
    );

    assert!(foreign.revoke(notification_id).await.is_err());
    assert_eq!(admin.revoke(notification_id).await?["removal_pending"], 2);
    let revoke = expect(&mut phone_socket, "notification.revoke").await?;
    ack(&mut phone_socket, revoke).await?;
    assert_eq!(admin.revoke(notification_id).await?["removal_confirmed"], 1);

    let service_reply = post(&admin,"/api/v1/management/services",json!({"name":"Operations","permissions":["config.sync","pools.assign","pools.remove","devices.list"]})).await?;
    let service_id = value(&service_reply, "service_id");
    let enrollment = post(
        &admin,
        &format!("/api/v1/management/services/{service_id}/enroll"),
        json!({}),
    )
    .await?;
    post(
        &phone,
        "/api/v1/management/enroll",
        json!({"invite":enrollment["invite"]}),
    )
    .await?;
    let managed = admin.create_pool("Operations alerts", "").await?;
    let managed_id = value(&managed, "pool_id");
    let config = format!("/api/v1/management/services/{service_id}/devices/{phone_id}/config");
    let desired =
        json!({"config_version":5,"pools":[{"pool_id":managed_id}],"groups":["engineering"]});
    assert!(put(&foreign, &config, desired.clone()).await.is_err());
    put(&admin, &config, desired.clone()).await?;
    let sync = expect(&mut phone_socket, "config.sync").await?;
    assert_eq!(sync.data["added"][0]["pool_id"], managed_id);
    ack(&mut phone_socket, sync).await?;
    assert_eq!(
        admin.request(HttpMethod::GET, &config, None, None).await?["config"]["acknowledged"],
        5
    );
    assert!(
        put(&admin, &config, json!({"config_version":4,"pools":[]}))
            .await
            .is_err()
    );

    admin.disconnect(pool_id, &phone_id, "Off rotation").await?;
    let disconnection = expect(&mut phone_socket, "pool.disconnected").await?;
    ack(&mut phone_socket, disconnection).await?;
    assert_eq!(
        admin.devices(pool_id).await?["devices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        admin.devices(managed_id).await?["devices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let offline = post(
        &admin,
        "/api/v1/notifications",
        json!({"pool_id":pool_id,"title":"While offline"}),
    )
    .await?;

    drop(server);
    let _server = serve(temp.path(), &origin).await?;
    let mut socket = connect(&desktop, false).await?;
    let tombstone = expect(&mut socket, "notification.revoke").await?;
    assert_eq!(tombstone.data["notification_id"], notification_id);
    // Read both queued events before acknowledging the first.
    let replay = expect(&mut socket, "notification.deliver").await?;
    assert_eq!(replay.data["notification_id"], offline["notification_id"]);
    ack(&mut socket, tombstone).await?;
    ack(&mut socket, replay).await?;
    assert_eq!(admin.revoke(notification_id).await?["removal_confirmed"], 2);
    Ok(())
}

#[tokio::test]
#[ignore = "local delivery benchmark"]
async fn loopback_delivery_benchmark() -> Result<()> {
    let temp = TempDir::new()?;
    let origin = format!("http://{}", TcpListener::bind("127.0.0.1:0")?.local_addr()?);
    let admin = Cnox::new(
        &origin,
        Some(key(temp.path(), "benchmark", "pools,notifications")?),
        true,
    )?;
    let anonymous = Cnox::new(&origin, None, true)?;
    let _server = serve(temp.path(), &origin).await?;
    let pool = post(
        &admin,
        "/api/v1/pools",
        json!({"name":"Benchmark","invite":{}}),
    )
    .await?;
    let (_, device) = register(&anonymous, &origin, "Simulated client").await?;
    post(
        &device,
        "/api/v1/pools/join",
        json!({"invite":pool["invite_id"]}),
    )
    .await?;
    let mut socket = connect(&device, false).await?;
    let mut times = Vec::new();
    for i in 0..120 {
        let start = Instant::now();
        post(
            &admin,
            "/api/v1/notifications",
            json!({"pool_id":pool["pool_id"],"title":format!("Delivery {i}")}),
        )
        .await?;
        let event = expect(&mut socket, "notification.deliver").await?;
        let latency = start.elapsed().as_secs_f64() * 1000.0;
        if i >= 20 {
            times.push(latency);
        }
        ack(&mut socket, event).await?;
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "N={} p50={:.3} ms p95={:.3} ms p99={:.3} ms max={:.3} ms",
        times.len(),
        times[49],
        times[94],
        times[98],
        times[99]
    );
    Ok(())
}

#[tokio::test]
async fn expiry_rotation_malformed_frames_and_rate_limit() -> Result<()> {
    let temp = TempDir::new()?;
    let origin = format!("http://{}", TcpListener::bind("127.0.0.1:0")?.local_addr()?);
    let admin = Cnox::new(
        &origin,
        Some(key(temp.path(), "tenant", "pools,notifications")?),
        true,
    )?;
    let anonymous = Cnox::new(&origin, None, true)?;
    let _server = serve(temp.path(), &origin).await?;
    let (device_id, device) = register(&anonymous, &origin, "Device").await?;
    let expiring = post(
        &admin,
        "/api/v1/pools",
        json!({"name":"One-second invitation","invite":{"expires_in":1}}),
    )
    .await?;
    let valid = post(
        &admin,
        "/api/v1/pools",
        json!({"name":"Target test","invite":{}}),
    )
    .await?;
    post(
        &device,
        "/api/v1/pools/join",
        json!({"invite":valid["invite_id"]}),
    )
    .await?;
    let base =
        json!({"pool_id":valid["pool_id"],"targets":{"type":"devices","device_ids":[device_id]}});
    let mut short = base.clone();
    short["title"] = json!("Will expire");
    short["ttl_seconds"] = json!(1);
    post(&admin, "/api/v1/notifications", short).await?;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(
        post(
            &device,
            "/api/v1/pools/join",
            json!({"invite":expiring["invite_id"]})
        )
        .await
        .is_err()
    );

    let mut durable = base;
    durable["title"] = json!("Targeted");
    let (first, second) = tokio::join!(
        admin.request(
            HttpMethod::POST,
            "/api/v1/notifications",
            Some(&durable),
            Some("concurrent")
        ),
        admin.request(
            HttpMethod::POST,
            "/api/v1/notifications",
            Some(&durable),
            Some("concurrent")
        ),
    );
    let first = first?;
    assert_eq!(first, second?);
    assert_eq!(first["target_count"], 1);

    let mut socket = connect(&device, false).await?;
    let packet = expect(&mut socket, "notification.deliver").await?;
    assert_eq!(packet.data["notification_id"], first["notification_id"]);
    ack(&mut socket, packet).await?;
    socket
        .send(Message::Text(r#"{"v":99,"op":"event.ack","seq":1}"#.into()))
        .await?;
    assert_eq!(
        expect(&mut socket, "error").await?.data["code"],
        "INVALID_ENVELOPE"
    );
    drop(socket);

    let profile = format!("/api/v1/devices/{device_id}");
    let rotation = device
        .request(
            HttpMethod::PATCH,
            &profile,
            Some(&json!({"rotate_credential":true})),
            None,
        )
        .await?;
    assert!(
        device
            .request(HttpMethod::GET, &profile, None, None)
            .await
            .is_err()
    );
    let new_client = Cnox::new(&origin, Some(value(&rotation, "credential").into()), true)?;
    assert_eq!(
        new_client
            .request(HttpMethod::GET, &profile, None, None)
            .await?["device"]["device_id"],
        device_id
    );

    for _ in 0..28 {
        let error = post(
            &new_client,
            "/api/v1/pools/preview",
            json!({"invite":"0000000"}),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("404"));
    }
    let error = post(
        &new_client,
        "/api/v1/pools/preview",
        json!({"invite":"0000000"}),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("429"));
    Ok(())
}
