#[cfg(windows)]
mod windows;

#[cfg(windows)]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cnox_client_core::desktop::Desktop::run(cnox_protocol::Platform::Windows, |sender, _| async {
        windows::Desktop::new(sender)
    })
    .await
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The CNox Windows client requires Windows.");
    std::process::exit(1);
}
