use anyhow::{Context, Result, ensure};
use cnox_client_core::{Client, Native, Notice, UserEvent};
use cnox_protocol::Platform;
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JObject, JString, JValue},
    sys::jstring,
};
use serde_json::{Value, json};
use std::sync::Mutex;
use tokio::sync::{mpsc, oneshot};

struct Android {
    vm: JavaVM,
    bridge: GlobalRef,
}

impl Android {
    fn call(&self, method: &str, arguments: &[&str]) -> Result<()> {
        let mut env = self.vm.attach_current_thread()?;
        env.with_local_frame(16, |env| -> Result<()> {
            let args = arguments
                .iter()
                .map(|text| env.new_string(text).map(JObject::from))
                .collect::<jni::errors::Result<Vec<_>>>()?;
            let values: Vec<_> = args.iter().map(JValue::Object).collect();
            let signature = format!("({})V", "Ljava/lang/String;".repeat(values.len()));
            if let Err(error) = env.call_method(self.bridge.as_obj(), method, signature, &values) {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                return Err(error.into());
            }
            Ok(())
        })
    }
}

impl Native for Android {
    async fn show(&mut self, notice: &Notice) -> Result<()> {
        self.call("showNotice", &[&serde_json::to_string(notice)?])
    }
    async fn remove(&mut self, id: &str) -> Result<()> {
        self.call("removeNotice", &[id])
    }
    async fn open_url(&mut self, url: &str) -> Result<()> {
        self.call("openUrl", &[url])
    }
    async fn view_text(&mut self, text: &str) -> Result<()> {
        self.call("viewText", &[text])
    }
    fn status(&mut self, status: &str) {
        let _ = self.call("updateStatus", &[status]);
    }
}

struct Running {
    actions: mpsc::Sender<UserEvent>,
    stop: Option<oneshot::Sender<()>>,
}
static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn read(env: &mut JNIEnv<'_>, input: &JString<'_>) -> Result<String> {
    Ok(env.get_string(input)?.into())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_cnox_app_NativeBridge_configure(
    mut env: JNIEnv<'_>,
    _receiver: JObject<'_>,
    directory: JString<'_>,
    command: JString<'_>,
    payload: JString<'_>,
) -> jstring {
    let result = (|| -> Result<Value> {
        let directory = read(&mut env, &directory)?;
        let command = read(&mut env, &command)?;
        let payload: Value = serde_json::from_str(&read(&mut env, &payload)?)?;
        let field = |name| payload[name].as_str().context("Missing input field");
        let mut client = Client::open(directory, false)
            .context("Stop background delivery before editing settings")?;
        runtime()?.block_on(async {
            match command.as_str() {
                "register" => {
                    client
                        .register(field("server")?, field("name")?, Platform::Android)
                        .await?;
                    Ok(json!({"device_id":client.identity().1}))
                }
                "profile" => {
                    let (server, id) = client.identity();
                    if id.is_empty() {
                        Ok(json!({"device_id":""}))
                    } else {
                        Ok(json!({"server":server,"profile":client.profile().await?}))
                    }
                }
                "preview" => client.invite(field("invite")?, false).await,
                "join" => client.invite(field("invite")?, true).await,
                "history" => Ok(serde_json::to_value(client.history())?),
                "clear" => {
                    client.clear()?;
                    Ok(json!({"ok":true}))
                }
                _ => anyhow::bail!("Unknown operation"),
            }
        })
    })();
    let reply = match result {
        Ok(value) => json!({"ok":true,"result":value}),
        Err(error) => json!({"ok":false,"error":error.to_string()}),
    };
    env.new_string(reply.to_string())
        .map_or(std::ptr::null_mut(), JString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_cnox_app_NativeBridge_listen(
    mut env: JNIEnv<'_>,
    _receiver: JObject<'_>,
    directory: JString<'_>,
    receiver: JObject<'_>,
) {
    let result = (|| -> Result<()> {
        let directory = read(&mut env, &directory)?;
        let mut native = Android {
            vm: env.get_java_vm()?,
            bridge: env.new_global_ref(&receiver)?,
        };
        let mut client = Client::open(directory, false)?;
        let (actions, mut events) = mpsc::channel(64);
        let (stop, stopped) = oneshot::channel();
        {
            let mut guard = RUNNING.lock().unwrap();
            ensure!(guard.is_none(), "Receiver already running");
            *guard = Some(Running {
                actions,
                stop: Some(stop),
            });
        }
        let result = runtime().and_then(|engine| {
            engine.block_on(async {
                tokio::select! {
                    result = client.run(&mut native,&mut events) => result,
                    _ = stopped => Ok(()),
                }
            })
        });
        *RUNNING.lock().unwrap() = None;
        result
    })();
    if let Err(error) = result
        && let Ok(reason) = env.new_string(error.to_string())
    {
        let _ = env.call_method(
            receiver,
            "updateStatus",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&reason)],
        );
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_cnox_app_NativeBridge_stop(
    _env: JNIEnv<'_>,
    _receiver: JObject<'_>,
) {
    if let Some(stop) = RUNNING
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|running| running.stop.take())
    {
        let _ = stop.send(());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_cnox_app_NativeBridge_action(
    mut env: JNIEnv<'_>,
    _receiver: JObject<'_>,
    notification: JString<'_>,
    button: JString<'_>,
) {
    if let (Ok(notification_id), Ok(button_id)) =
        (read(&mut env, &notification), read(&mut env, &button))
        && let Some(running) = RUNNING.lock().unwrap().as_ref()
    {
        let action = if button_id.is_empty() {
            UserEvent::Read(notification_id)
        } else {
            UserEvent::Action {
                notification_id,
                button_id,
            }
        };
        let _ = running.actions.try_send(action);
    }
}
