use anyhow::{Context, Result, ensure};
use cnox_protocol::{Envelope, NotificationInput};
use cnox_sdk::Cnox;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;

#[tokio::main]
async fn main() -> Result<()> {
    let sdk = Cnox::new(
        &std::env::var("CNOX_SERVER")?,
        Some(std::env::var("CNOX_API_KEY")?),
        false,
    )?;
    let pool = std::env::var("CNOX_POOL_ID")?;
    let mut socket = sdk.websocket(true).await?;
    socket
        .send(Message::Text(
            serde_json::to_string(&sdk.authentication()?)?.into(),
        ))
        .await?;
    let auth = socket
        .next()
        .await
        .context("Missing authentication response")??;
    let auth: Envelope = serde_json::from_str(auth.to_text()?)?;
    ensure!(auth.op == "auth.ok", "Service authentication failed");
    let input: NotificationInput = serde_json::from_value(json!({
        "pool_id":pool,"title":"Rust SDK test","buttons":[
            {"type":"callback","id":"ack","text":"Acknowledge","callback_id":"sdk_example"}
        ]
    }))?;
    let sent = sdk.send(&input, None).await?;
    while let Some(frame) = socket.next().await {
        match frame? {
            Message::Ping(_) => socket.flush().await?,
            Message::Text(text) => {
                let event: Envelope = serde_json::from_str(&text)?;
                if event.op == "notification.action"
                    && event.data["notification_id"] == sent["notification_id"]
                {
                    let result = Envelope::new(
                        "notification.action.result",
                        json!({
                            "event_id":event.data["event_id"],"ok":true,"message":"Example callback received"
                        }),
                    );
                    socket
                        .send(Message::Text(serde_json::to_string(&result)?.into()))
                        .await?;
                } else if event.op == "result"
                    && event.data["request_op"] == "notification.action.result"
                {
                    ensure!(event.data["ok"] == true, "Server rejected callback result");
                    return Ok(());
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    anyhow::bail!("Service session closed before callback completion")
}
