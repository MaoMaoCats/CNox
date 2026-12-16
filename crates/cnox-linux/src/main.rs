#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    if std::env::args_os().len() == 1 {
        return cnox_client_ui::launch(cnox_protocol::Platform::Linux, |sender| {
            linux::Desktop::new(sender)
        });
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run_command())
}

#[cfg(target_os = "linux")]
async fn run_command() -> anyhow::Result<()> {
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
