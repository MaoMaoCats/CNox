#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cnox_client_core::desktop::Desktop::run(cnox_protocol::Platform::Linux, |sender, _| {
        linux::Desktop::new(sender)
    })
    .await
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The CNox Linux client requires Linux.");
    std::process::exit(1);
}
