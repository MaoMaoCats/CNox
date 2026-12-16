#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    if std::env::args_os().len() == 1 {
        return cnox_client_ui::launch(cnox_protocol::Platform::Windows, |sender| async {
            windows::Desktop::new(sender)
        });
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run_command())
}

#[cfg(windows)]
async fn run_command() -> anyhow::Result<()> {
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
