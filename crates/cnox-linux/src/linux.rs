use anyhow::{Context, Result};
use cnox_client_core::{Native, Notice, UserEvent};
use futures_util::StreamExt;
use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;
use zbus::{Connection, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.Notifications";
const OBJECT: &str = "/org/freedesktop/Notifications";

pub struct Desktop {
    proxy: Proxy<'static>,
    ids: Arc<Mutex<BTreeMap<u32, String>>>,
    markup: bool,
    actions: bool,
}

impl Desktop {
    pub async fn new(sender: mpsc::Sender<UserEvent>) -> Result<Self> {
        let connection = Connection::session().await?;
        let proxy = Proxy::new_owned(connection, SERVICE, OBJECT, SERVICE).await?;
        let capabilities: Vec<String> = proxy.call("GetCapabilities", &()).await?;
        let ids = Arc::new(Mutex::new(BTreeMap::<u32, String>::new()));
        let ids_for_actions = ids.clone();
        let mut stream = proxy.receive_signal("ActionInvoked").await?;
        let mut closed = proxy.receive_signal("NotificationClosed").await?;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    signal = stream.next() => {
                        let Some(signal) = signal else { break };
                        if let Ok((native_id,key)) = signal.body().deserialize::<(u32,String)>()
                            && let Some(id) = ids_for_actions.lock().unwrap().get(&native_id).cloned() {
                            let action = if key == "default" { UserEvent::Read(id) }
                                else if let Some(button) = key.strip_prefix("cnox:") {
                                    UserEvent::Action { notification_id:id,button_id:button.to_owned() }
                                } else { continue };
                            let _ = sender.try_send(action);
                        }
                    }
                    signal = closed.next() => {
                        let Some(signal) = signal else { break };
                        if let Ok((native_id,_)) = signal.body().deserialize::<(u32,u32)>() {
                            ids_for_actions.lock().unwrap().remove(&native_id);
                        }
                    }
                }
            }
        });
        Ok(Self {
            proxy,
            ids,
            markup: capabilities
                .iter()
                .any(|capability| capability == "body-markup"),
            actions: capabilities
                .iter()
                .any(|capability| capability == "actions"),
        })
    }
}

impl Native for Desktop {
    async fn show(&mut self, notice: &Notice) -> Result<()> {
        let mut actions = Vec::new();
        if self.actions {
            actions.extend(["default".to_owned(), "Open".to_owned()]);
            for button in &notice.content.buttons {
                actions.extend([format!("cnox:{}", button.id()), button.label().to_owned()]);
            }
        }
        let body = if self.markup {
            notice
                .content
                .description
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        } else {
            notice.content.description.clone()
        };
        let previous = self
            .ids
            .lock()
            .unwrap()
            .iter()
            .find(|(_, id)| **id == notice.notification_id)
            .map_or(0, |(id, _)| *id);
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let native_id: u32 = self
            .proxy
            .call(
                "Notify",
                &(
                    "CNox",
                    previous,
                    "",
                    notice.content.title.as_str(),
                    body,
                    actions,
                    hints,
                    -1i32,
                ),
            )
            .await?;
        let mut ids = self.ids.lock().unwrap();
        if native_id != previous {
            ids.remove(&previous);
        }
        ids.insert(native_id, notice.notification_id.clone());
        Ok(())
    }

    async fn remove(&mut self, id: &str) -> Result<()> {
        let native_id = self
            .ids
            .lock()
            .unwrap()
            .iter()
            .find(|(_, known)| *known == id)
            .map(|(key, _)| *key);
        if let Some(native_id) = native_id {
            let _ = self
                .proxy
                .call::<_, _, ()>("CloseNotification", &(native_id,))
                .await;
            self.ids.lock().unwrap().remove(&native_id);
        }
        Ok(())
    }

    async fn open_url(&mut self, url: &str) -> Result<()> {
        let mut child = Command::new("xdg-open")
            .arg(url)
            .spawn()
            .context("Could not open default browser")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    async fn view_text(&mut self, text: &str) -> Result<()> {
        let mut child = Command::new("zenity")
            .args([
                "--text-info",
                "--title=CNox notification",
                "--width=520",
                "--height=320",
            ])
            .stdin(Stdio::piped())
            .spawn()
            .context("Viewing text requires zenity")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn status(&mut self, status: &str) {
        eprintln!("{status}");
    }
}
