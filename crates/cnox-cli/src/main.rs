use anyhow::Result;
use clap::Parser;
use cnox_sdk::{Cnox, HttpMethod};

#[derive(Parser)]
#[command(about = "Inspect CNox and call authenticated administrative REST endpoints")]
struct Cli {
    #[arg(long, env = "CNOX_SERVER", default_value = "https://localhost")]
    server: String,
    #[arg(long, env = "CNOX_API_KEY", hide_env_values = true)]
    api_key: Option<String>,
    #[arg(long)]
    insecure_local: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Subcommand)]
enum Command {
    Status,
    Request {
        method: HttpMethod,
        path: String,
        #[arg(long, conflicts_with = "file")]
        json: Option<String>,
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let sdk = Cnox::new(&cli.server, cli.api_key, cli.insecure_local)?;
    let response = match cli.command {
        Command::Status => {
            sdk.request(HttpMethod::GET, "/api/v1/info", None, None)
                .await?
        }
        Command::Request {
            method,
            path,
            json,
            file,
            idempotency_key,
        } => {
            let body = json.or(file.map(std::fs::read_to_string).transpose()?);
            let body = body.as_deref().map(serde_json::from_str).transpose()?;
            sdk.request(method, &path, body.as_ref(), idempotency_key.as_deref())
                .await?
        }
    };
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}
