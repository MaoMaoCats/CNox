use crate::{Client, Native, UserEvent};
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use cnox_protocol::Platform;
use serde_json::Value;
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
};
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(about = "CNox notification client")]
pub struct Desktop {
    #[arg(long, env = "CNOX_CLIENT_DATA")]
    data_dir: Option<PathBuf>,
    #[arg(long)]
    insecure_local: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Register {
        server: String,
        name: String,
    },
    Join {
        #[arg(long, conflicts_with = "qr_image")]
        invite: Option<String>,
        #[arg(long)]
        qr_image: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
    Profile,
    Rename {
        name: String,
    },
    Rotate,
    Leave {
        pool: String,
    },
    Mute {
        pool: String,
        #[arg(long)]
        unmute: bool,
    },
    History {
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        pool: Option<String>,
        #[arg(long)]
        unread: bool,
    },
    ClearHistory {
        #[arg(long, required = true)]
        yes: bool,
    },
    Listen,
}

pub fn read_qr(image: &std::path::Path) -> Result<String> {
    let image = image::ImageReader::open(image)?
        .with_guessed_format()?
        .decode()?
        .into_luma8();
    let mut grid = rqrr::PreparedImage::prepare(image);
    for code in grid.detect_grids() {
        if let Ok((_, text)) = code.decode()
            && text.starts_with("cnox://")
        {
            return Ok(text);
        }
    }
    anyhow::bail!("No CNox invitation QR was found")
}

fn print(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

impl Desktop {
    pub async fn run<N: Native, F: Future<Output = Result<N>>>(
        platform: Platform,
        create_native: impl FnOnce(mpsc::Sender<UserEvent>, &std::path::Path) -> F,
    ) -> Result<()> {
        let args = Self::parse();
        let directory = args.data_dir.map_or_else(default_directory, Ok)?;
        let mut client = Client::open(&directory, args.insecure_local)?;
        match args.command {
            Command::Register { server, name } => {
                client.register(&server, &name, platform).await?;
                println!("Device ID {}", client.identity().1);
            }
            Command::Join {
                invite,
                qr_image,
                yes,
            } => {
                let mut invite = match (invite, qr_image) {
                    (Some(text), None) => text,
                    (None, Some(path)) => read_qr(&path)?,
                    _ => {
                        print!("Invitation ID or link: ");
                        io::stdout().flush()?;
                        let mut input = String::new();
                        io::stdin().lock().read_line(&mut input)?;
                        input
                    }
                };
                invite.truncate(invite.trim_end().len());
                print(&client.invite(&invite, false).await?)?;
                if !yes {
                    print!("Accept this invitation? [y/N] ");
                    io::stdout().flush()?;
                    let mut answer = String::new();
                    io::stdin().lock().read_line(&mut answer)?;
                    if !answer.trim().eq_ignore_ascii_case("y") {
                        return Ok(());
                    }
                }
                print(&client.invite(&invite, true).await?)?;
            }
            Command::Profile => print(&client.profile().await?)?,
            Command::Rename { name } => print(&client.rename(&name).await?)?,
            Command::Rotate => client.rotate().await?,
            Command::Leave { pool } => print(&client.leave(&pool).await?)?,
            Command::Mute { pool, unmute } => client.mute(&pool, !unmute)?,
            Command::History {
                search,
                pool,
                unread,
            } => {
                let search = search.map(|value| value.to_lowercase());
                let entries: Vec<_> = client
                    .history()
                    .into_iter()
                    .filter(|notice| {
                        (!unread || !notice.read)
                            && pool.as_ref().is_none_or(|pool| pool == &notice.pool_id)
                            && search.as_ref().is_none_or(|text| {
                                notice.content.title.to_lowercase().contains(text)
                                    || notice.content.description.to_lowercase().contains(text)
                            })
                    })
                    .collect();
                print(&serde_json::to_value(entries)?)?;
            }
            Command::ClearHistory { yes } => {
                if yes {
                    client.clear()?;
                }
            }
            Command::Listen => {
                let (sender, mut receiver) = mpsc::channel(64);
                let mut native = create_native(sender, &directory).await?;
                tokio::select! {
                    result = client.run(&mut native,&mut receiver) => result?,
                    result = tokio::signal::ctrl_c() => result?,
                }
            }
        }
        Ok(())
    }
}

pub fn default_directory() -> Result<PathBuf> {
    directories::ProjectDirs::from("org", "CNox", "CNox")
        .map(|project| project.data_local_dir().to_owned())
        .context("Choose a client data directory")
}
