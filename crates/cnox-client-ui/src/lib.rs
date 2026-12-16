mod view;

use anyhow::{Result, anyhow};
use cnox_client_core::{Client, Native, Notice, UserEvent, desktop};
use cnox_protocol::Platform;
use eframe::egui;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

#[derive(Clone, Default)]
struct State {
    device_id: String,
    origin: String,
    connection: String,
    profile: Value,
    history: Arc<Vec<Notice>>,
    invitation: Option<(String, Value)>,
    feedback: String,
    muted: Vec<String>,
}

#[derive(Clone)]
struct Model {
    state: Arc<Mutex<State>>,
    ui: egui::Context,
}

impl Model {
    fn set(&self, update: impl FnOnce(&mut State)) {
        update(&mut self.state.lock().unwrap());
        self.ui.request_repaint();
    }
    fn error(&self, error: impl std::fmt::Display) {
        self.set(|state| state.feedback = error.to_string());
    }
}

enum Command {
    Register { origin: String, name: String },
    Preview(String),
    Import(PathBuf),
    Accept(String),
    Refresh,
    Rename(String),
    Rotate,
    Leave(String),
    Mute(String, bool),
    Clear,
}

struct Notifier<N> {
    inner: N,
    model: Model,
}

impl<N: Native> Native for Notifier<N> {
    async fn show(&mut self, notice: &Notice) -> Result<()> {
        self.inner.show(notice).await
    }
    async fn remove(&mut self, id: &str) -> Result<()> {
        self.inner.remove(id).await
    }
    async fn open_url(&mut self, url: &str) -> Result<()> {
        self.inner.open_url(url).await
    }
    async fn view_text(&mut self, text: &str) -> Result<()> {
        self.inner.view_text(text).await
    }
    fn status(&mut self, status: &str) {
        self.model.set(|state| state.connection = status.to_owned());
    }
    fn history_changed(&mut self, client: &Client) {
        self.model
            .set(|state| state.history = Arc::new(client.history()));
    }
}

pub fn launch<N: Native, F: Future<Output = Result<N>>>(
    platform: Platform,
    create_native: impl FnOnce(mpsc::Sender<UserEvent>) -> F + Send + 'static,
) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 740.0])
            .with_min_inner_size([420.0, 460.0]),
        ..Default::default()
    };
    eframe::run_native(
        "CNox",
        options,
        Box::new(move |creation| {
            let ui = creation.egui_ctx.clone();
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                ui.style_mut_of(theme, |style| {
                    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
                    style.spacing.button_padding = egui::vec2(12.0, 7.0);
                    style.spacing.interact_size.y = 32.0;
                    style.animation_time = 0.0;
                });
            }
            let (sender, commands) = mpsc::channel(16);
            let (action_sender, actions) = mpsc::channel(64);
            let model = Model {
                state: Arc::new(Mutex::new(State::default())),
                ui,
            };
            let worker_model = model.clone();
            let native_actions = action_sender.clone();
            std::thread::Builder::new()
                .name("CNox desktop receiver".into())
                .spawn(move || {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(anyhow::Error::from)
                        .and_then(|runtime| {
                            runtime.block_on(worker(
                                platform,
                                create_native,
                                native_actions,
                                commands,
                                actions,
                                worker_model.clone(),
                            ))
                        });
                    if let Err(error) = result {
                        worker_model.error(error);
                    }
                })?;
            Ok(Box::new(view::Window::new(
                platform,
                model,
                sender,
                action_sender,
            )))
        }),
    )
    .map_err(|error| anyhow!("{error}"))
}

async fn worker<N: Native, F: Future<Output = Result<N>>>(
    platform: Platform,
    create_native: impl FnOnce(mpsc::Sender<UserEvent>) -> F,
    native_actions: mpsc::Sender<UserEvent>,
    mut commands: mpsc::Receiver<Command>,
    mut actions: mpsc::Receiver<UserEvent>,
    model: Model,
) -> Result<()> {
    let directory = desktop::default_directory()?;
    let insecure_local = std::env::var_os("CNOX_INSECURE_LOCAL").is_some_and(|value| value == "1");
    let mut client = Client::open(directory, insecure_local).map_err(|error| {
        anyhow!("Could not open device data. Close any existing CNox receiver. {error}")
    })?;
    let mut factory = Some((create_native, native_actions));
    let mut notifier = None;
    let mut reconnect = true;
    refresh(&client, &model).await;
    loop {
        if reconnect
            && !client.identity().1.is_empty()
            && let Some((create, sender)) = factory.take()
        {
            match create(sender).await {
                Ok(inner) => {
                    notifier = Some(Notifier {
                        inner,
                        model: model.clone(),
                    })
                }
                Err(error) => {
                    model.set(|state| state.connection = "Offline".to_owned());
                    model.error(format!(
                        "Could not connect to the notification service. {error}"
                    ));
                }
            }
        }
        let command = if reconnect
            && !client.identity().1.is_empty()
            && let Some(native) = &mut notifier
        {
            tokio::select! {
                biased;
                command = commands.recv() => command,
                result = client.run(native,&mut actions) => {
                    reconnect = false;
                    if let Err(error)=result { model.error(error); }
                    continue;
                }
            }
        } else {
            commands.recv().await
        };
        let Some(command) = command else {
            return Ok(());
        };
        reconnect = true;
        model.set(|state| state.feedback.clear());
        if let Err(error) = perform(command, platform, &mut client, &model).await {
            model.error(error);
        }
    }
}

async fn refresh(client: &Client, model: &Model) {
    let (origin, id) = client.identity();
    let profile = if id.is_empty() {
        Value::Null
    } else {
        match client.profile().await {
            Ok(profile) => profile,
            Err(error) => {
                model.error(error);
                Value::Null
            }
        }
    };
    let muted = profile["pools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pool| pool["pool_id"].as_str())
        .filter(|pool| client.is_muted(pool))
        .map(str::to_owned)
        .collect();
    model.set(|state| {
        state.device_id = id.to_owned();
        state.origin = origin.to_owned();
        state.history = Arc::new(client.history());
        if !profile.is_null() {
            state.profile = profile;
            state.muted = muted;
        }
    });
}

async fn perform(
    command: Command,
    platform: Platform,
    client: &mut Client,
    model: &Model,
) -> Result<()> {
    match command {
        Command::Register { origin, name } => client.register(&origin, &name, platform).await?,
        Command::Preview(invite) => {
            let preview = client.invite(&invite, false).await?;
            model.set(|state| state.invitation = Some((invite, preview)));
            return Ok(());
        }
        Command::Import(path) => {
            let invite = desktop::read_qr(&path)?;
            let preview = client.invite(&invite, false).await?;
            model.set(|state| state.invitation = Some((invite, preview)));
            return Ok(());
        }
        Command::Accept(invite) => {
            client.invite(&invite, true).await?;
            model.set(|state| state.invitation = None);
        }
        Command::Refresh => {}
        Command::Rename(name) => {
            client.rename(&name).await?;
        }
        Command::Rotate => {
            client.rotate().await?;
            model.set(|state| state.feedback = "Device credential updated.".into());
        }
        Command::Leave(pool) => {
            client.leave(&pool).await?;
        }
        Command::Mute(pool, value) => {
            client.mute(&pool, value)?;
        }
        Command::Clear => {
            client.clear()?;
        }
    }
    refresh(client, model).await;
    Ok(())
}
