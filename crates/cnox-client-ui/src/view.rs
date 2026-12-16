use crate::{Command, Model, State};
use cnox_client_core::{Notice, UserEvent};
use cnox_protocol::{Platform, Priority};
use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, RichText, ScrollArea, TextEdit, Ui,
};
use serde_json::Value;
use std::path::PathBuf;
use tokio::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Activity,
    Pools,
    Settings,
}

pub struct Window {
    platform: Platform,
    model: Model,
    sender: mpsc::Sender<Command>,
    actions: mpsc::Sender<UserEvent>,
    tab: Tab,
    origin: String,
    name: String,
    invite: String,
    image: String,
    search: String,
    filter_pool: String,
    unread_only: bool,
    filter_provider: String,
    filter_priority: Option<Priority>,
    filter_days: Option<u64>,
    confirmation: Option<Command>,
}

impl Window {
    pub fn new(
        platform: Platform,
        model: Model,
        sender: mpsc::Sender<Command>,
        actions: mpsc::Sender<UserEvent>,
    ) -> Self {
        Self {
            platform,
            model,
            sender,
            actions,
            tab: Tab::Activity,
            origin: String::new(),
            name: String::new(),
            invite: String::new(),
            image: String::new(),
            search: String::new(),
            filter_pool: String::new(),
            unread_only: false,
            filter_provider: String::new(),
            filter_priority: None,
            filter_days: None,
            confirmation: None,
        }
    }

    fn command(&self, command: Command) {
        if self.sender.try_send(command).is_err() {
            self.model.error("The CNox receiver is unavailable.");
        }
    }

    fn open_notice(&self, notice: &Notice, button: Option<&str>) {
        let id = notice.notification_id.clone();
        let action = match button {
            Some(button) => UserEvent::Action {
                notification_id: id,
                button_id: button.to_owned(),
            },
            None => UserEvent::Read(id),
        };
        if self.actions.try_send(action).is_err() {
            self.model.error("The receiver could not queue the action.");
        }
    }

    fn fields(&mut self, ui: &mut Ui) {
        ui.heading("Connect this device");
        ui.add_space(4.0);
        ui.label("Server address");
        ui.add(
            TextEdit::singleline(&mut self.origin)
                .hint_text("https://")
                .desired_width(360.0),
        );
        ui.label("Device name");
        ui.add(TextEdit::singleline(&mut self.name).desired_width(360.0));
        if ui
            .add_enabled(
                !self.origin.trim().is_empty() && !self.name.trim().is_empty(),
                egui::Button::new("Register device"),
            )
            .clicked()
        {
            self.command(Command::Register {
                origin: self.origin.trim().into(),
                name: self.name.trim().into(),
            });
        }
    }

    fn activity(&mut self, ui: &mut Ui, state: &State) {
        ui.heading("Recent notifications");
        let pools = state.profile["pools"].as_array();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("Search titles and messages")
                    .desired_width(220.0),
            );
            ui.checkbox(&mut self.unread_only, "Unread");
            egui::ComboBox::from_id_salt("pool-filter")
                .selected_text(
                    pools
                        .into_iter()
                        .flatten()
                        .find(|pool| pool["pool_id"] == self.filter_pool)
                        .and_then(|pool| pool["name"].as_str())
                        .unwrap_or("All pools"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter_pool, String::new(), "All pools");
                    for pool in pools.into_iter().flatten() {
                        ui.selectable_value(
                            &mut self.filter_pool,
                            text(pool, "pool_id").into(),
                            text(pool, "name"),
                        );
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            let providers: std::collections::BTreeSet<_> = pools
                .into_iter()
                .flatten()
                .filter_map(|pool| pool["provider"].as_str())
                .collect();
            egui::ComboBox::from_id_salt("provider-filter")
                .selected_text(if self.filter_provider.is_empty() {
                    "All providers"
                } else {
                    &self.filter_provider
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter_provider, String::new(), "All providers");
                    for provider in providers {
                        ui.selectable_value(&mut self.filter_provider, provider.into(), provider);
                    }
                });
            egui::ComboBox::from_id_salt("date-filter")
                .selected_text(match self.filter_days {
                    Some(1) => "Past day",
                    Some(7) => "Past week",
                    _ => "Any date",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter_days, None, "Any date");
                    ui.selectable_value(&mut self.filter_days, Some(1), "Past day");
                    ui.selectable_value(&mut self.filter_days, Some(7), "Past week");
                });
            egui::ComboBox::from_id_salt("priority-filter")
                .selected_text(
                    self.filter_priority
                        .map_or("All priorities", priority_label),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter_priority, None, "All priorities");
                    for priority in [
                        Priority::Low,
                        Priority::Normal,
                        Priority::High,
                        Priority::Critical,
                    ] {
                        ui.selectable_value(
                            &mut self.filter_priority,
                            Some(priority),
                            priority_label(priority),
                        );
                    }
                });
        });
        ui.add_space(8.0);
        let query = self.search.trim().to_lowercase();
        let time = now();
        let filtered = state.history.iter().filter(|notice| {
            (!self.unread_only || !notice.read)
                && (self.filter_pool.is_empty() || notice.pool_id == self.filter_pool)
                && self
                    .filter_days
                    .is_none_or(|days| time.saturating_sub(notice.created_at) <= days * 86400)
                && self
                    .filter_priority
                    .is_none_or(|priority| notice.content.priority == priority)
                && (self.filter_provider.is_empty()
                    || pools.into_iter().flatten().any(|pool| {
                        pool["pool_id"] == notice.pool_id
                            && pool["provider"] == self.filter_provider
                    }))
                && (query.is_empty()
                    || notice.content.title.to_lowercase().contains(&query)
                    || notice.content.description.to_lowercase().contains(&query))
        });
        let mut count = 0;
        for notice in filtered {
            let pool = pools
                .into_iter()
                .flatten()
                .find(|pool| pool["pool_id"] == notice.pool_id);
            self.notice(ui, notice, pool.map(|pool| text(pool, "name")));
            count += 1;
        }
        if count == 0 {
            ui.label(if state.history.is_empty() {
                "No notifications yet."
            } else {
                "No notifications match these filters."
            });
        }
    }

    fn notice(&self, ui: &mut Ui, notice: &Notice, pool: Option<&str>) {
        pane(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&notice.content.title).size(17.0).strong());
                if !notice.read {
                    ui.label(RichText::new("Unread").strong().color(accent(ui)));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if let Some(pool) = pool {
                    ui.label(RichText::new(pool).weak());
                }
                if notice.content.priority != Priority::Normal {
                    ui.label(priority_label(notice.content.priority));
                }
            });
            if !notice.content.description.is_empty() {
                ui.label(&notice.content.description);
            }
            ui.horizontal_wrapped(|ui| {
                if !notice.read && ui.button("Mark read").clicked() {
                    self.open_notice(notice, None);
                }
                for button in &notice.content.buttons {
                    if ui
                        .add_enabled(notice.expires_at > now(), egui::Button::new(button.label()))
                        .clicked()
                    {
                        self.open_notice(notice, Some(button.id()));
                    }
                    if let Some(state) = notice.actions.get(button.id()) {
                        ui.label(RichText::new(text(state, "status")).weak());
                    }
                }
            });
        });
    }

    fn pools(&mut self, ui: &mut Ui, state: &State) {
        ui.heading("Notification pools");
        ui.label("Invitation ID or link");
        ui.horizontal_wrapped(|ui| {
            ui.add(TextEdit::singleline(&mut self.invite).desired_width(260.0));
            if ui
                .add_enabled(
                    !self.invite.trim().is_empty(),
                    egui::Button::new("Review invitation"),
                )
                .clicked()
            {
                self.command(Command::Preview(self.invite.trim().into()));
            }
        });
        ui.collapsing("Import a QR image", |ui| {
            ui.label("PNG or JPEG file path");
            ui.horizontal_wrapped(|ui| {
                ui.add(TextEdit::singleline(&mut self.image).desired_width(260.0));
                if ui
                    .add_enabled(
                        !self.image.trim().is_empty(),
                        egui::Button::new("Read QR image"),
                    )
                    .clicked()
                {
                    self.command(Command::Import(PathBuf::from(self.image.trim())));
                }
            });
        });
        for pool in state.profile["pools"].as_array().into_iter().flatten() {
            let id = text(pool, "pool_id");
            pane(ui, |ui| {
                ui.label(RichText::new(text(pool, "name")).size(17.0).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(pool, "provider"));
                    ui.label(
                        RichText::new(if pool["membership"]["managed_by"].is_string() {
                            "Managed"
                        } else {
                            "Joined"
                        })
                        .weak(),
                    );
                });
                ui.label(RichText::new(id).monospace().weak());
                let description = text(pool, "description");
                if !description.is_empty() {
                    ui.label(description);
                }
                ui.horizontal_wrapped(|ui| {
                    let muted = state.muted.iter().any(|pool| pool == id);
                    if ui
                        .button(if muted { "Unmute pool" } else { "Mute pool" })
                        .clicked()
                    {
                        self.command(Command::Mute(id.into(), !muted));
                    }
                    if ui.button("View history").clicked() {
                        self.filter_pool = id.into();
                        self.tab = Tab::Activity;
                    }
                    if ui.button("Leave pool").clicked() {
                        self.confirmation = Some(Command::Leave(id.into()));
                    }
                });
            });
        }
        if state.profile["pools"].as_array().is_some_and(Vec::is_empty) {
            ui.label("No pools joined.");
        }
    }

    fn settings(&mut self, ui: &mut Ui, state: &State) {
        ui.heading("Settings");
        pane(ui, |ui| {
            ui.label(RichText::new("Device").strong());
            ui.label(format!("{}  ·  {}", platform(self.platform), state.origin));
            ui.label(RichText::new(&state.device_id).monospace());
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.name)
                        .hint_text("New device name")
                        .desired_width(220.0),
                );
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty(),
                        egui::Button::new("Rename device"),
                    )
                    .clicked()
                {
                    self.command(Command::Rename(self.name.trim().into()));
                }
            });
            if ui.button("Rotate device credential").clicked() {
                self.confirmation = Some(Command::Rotate);
            }
        });
        pane(ui, |ui| {
            ui.label(RichText::new("Appearance").strong());
            egui::widgets::global_theme_preference_buttons(ui);
        });
        pane(ui, |ui| {
            ui.label(RichText::new("Local history").strong());
            ui.label("CNox retains up to 1,000 notifications for 30 days.");
            if ui.button("Clear history").clicked() {
                self.confirmation = Some(Command::Clear);
            }
        });
        ui.label(RichText::new(format!("CNox {}", env!("CARGO_PKG_VERSION"))).weak());
    }

    fn dialog(&mut self, ctx: &egui::Context, state: &State) {
        if let Some((invite, details)) = &state.invitation {
            let item = if details["pool"].is_object() {
                &details["pool"]
            } else {
                &details["service"]
            };
            let permissions = details["permissions"]
                .as_array()
                .or_else(|| item["permissions"].as_array());
            egui::Modal::new(egui::Id::unique("invitation")).show(ctx, |ui| {
                ui.heading(text(item, "name"));
                ui.label(format!("Server  {}", text(details, "server")));
                ui.label(format!("Provider  {}", text(item, "provider")));
                if let Some(permissions) = permissions {
                    for permission in permissions.iter().filter_map(Value::as_str) {
                        ui.label(permission);
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.model.set(|state| state.invitation = None);
                    }
                    if ui.button("Accept invitation").clicked() {
                        self.command(Command::Accept(invite.clone()));
                    }
                });
                if !state.feedback.is_empty() {
                    ui.label(&state.feedback);
                }
            });
        }
        if let Some(command) = self.confirmation.take() {
            let prompt = match &command {
                Command::Clear => "Clear local notification history?",
                Command::Rotate => "Rotate this device's credential?",
                _ => "Leave this pool?",
            };
            let mut resolved = false;
            egui::Modal::new(egui::Id::unique("confirmation")).show(ctx, |ui| {
                ui.heading(prompt);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        resolved = true;
                    }
                    if ui.button("Confirm").clicked() {
                        resolved = true;
                        self.command(match &command {
                            Command::Clear => Command::Clear,
                            Command::Rotate => Command::Rotate,
                            Command::Leave(pool) => Command::Leave(pool.clone()),
                            _ => unreachable!(),
                        });
                    }
                });
            });
            if !resolved {
                self.confirmation = Some(command);
            }
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let state = self.model.state.lock().unwrap().clone();
        let ctx = ui.ctx().clone();
        Frame::new()
            .inner_margin(Margin::symmetric(26, 20))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("CNox")
                            .font(FontId::proportional(24.0))
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !state.connection.is_empty() {
                            let status = RichText::new(&state.connection).size(13.0);
                            ui.label(if state.connection == "Connected" {
                                status.color(accent(ui))
                            } else {
                                status
                            });
                        }
                    });
                });
                ui.separator();
                if !state.feedback.is_empty() {
                    ui.label(&state.feedback);
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if state.device_id.is_empty() {
                            self.fields(ui);
                            return;
                        }
                        let name = state.profile["device"]["name"]
                            .as_str()
                            .unwrap_or("This device");
                        ui.heading(name);
                        let pool_count = state.profile["pools"].as_array().map_or(0, Vec::len);
                        let pool_label = if pool_count == 1 { "pool" } else { "pools" };
                        ui.label(format!(
                            "{}  ·  {pool_count} {pool_label}",
                            platform(self.platform)
                        ));
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut self.tab, Tab::Activity, "Activity");
                            ui.selectable_value(&mut self.tab, Tab::Pools, "Pools");
                            ui.selectable_value(&mut self.tab, Tab::Settings, "Settings");
                            if ui.button("Refresh device").clicked() {
                                self.command(Command::Refresh);
                            }
                        });
                        ui.separator();
                        ui.add_space(4.0);
                        match self.tab {
                            Tab::Activity => self.activity(ui, &state),
                            Tab::Pools => self.pools(ui, &state),
                            Tab::Settings => self.settings(ui, &state),
                        }
                    });
            });
        self.dialog(&ctx, &state);
    }
}

fn pane(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(8)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}
fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(121, 218, 198)
    } else {
        Color32::from_rgb(12, 110, 90)
    }
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn platform(value: Platform) -> &'static str {
    match value {
        Platform::Linux => "Linux",
        Platform::Windows => "Windows",
        Platform::Android => "Android",
    }
}

fn priority_label(priority: Priority) -> &'static str {
    match priority {
        Priority::Low => "Low",
        Priority::Normal => "Normal",
        Priority::High => "High",
        Priority::Critical => "Critical",
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
