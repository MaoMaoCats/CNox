use anyhow::{Result, ensure};
use cnox_client_core::{Native, Notice, UserEvent};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use windows_sys::Win32::{
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{MB_OK, MessageBoxW, SW_SHOWNORMAL},
    },
};
use winrt_toast_reborn::{Action, Toast, ToastManager};

const APP_ID: &str = "CNox.CNox.Notifications";

pub struct Desktop {
    sender: mpsc::Sender<UserEvent>,
}

impl Desktop {
    pub fn new(sender: mpsc::Sender<UserEvent>) -> Result<Self> {
        let _apartment = Apartment::new()?;
        winrt_toast_reborn::register(APP_ID, "CNox", None)?;
        Ok(Self { sender })
    }
}

struct Apartment;

impl Apartment {
    fn new() -> Result<Self> {
        // The desktop receiver uses the MTA on the thread showing the toast.
        let result = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
        ensure!(result >= 0, "COM initialization failed ({result:#x})");
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn tag(id: &str) -> String {
    hex::encode(&Sha256::digest(id.as_bytes())[..8])
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .filter(|char| *char != 0)
        .chain([0])
        .collect()
}

impl Native for Desktop {
    async fn show(&mut self, notice: &Notice) -> Result<()> {
        let _apartment = Apartment::new()?;
        let mut toast = Toast::new();
        toast
            .tag(tag(&notice.notification_id))
            .text1(&notice.content.title)
            .text2(&notice.content.description);
        for (index, button) in notice.content.buttons.iter().enumerate() {
            toast.action(Action::new(button.label(), format!("cnox-{index}"), ""));
        }
        let id = notice.notification_id.clone();
        let buttons: Vec<_> = notice
            .content
            .buttons
            .iter()
            .map(|button| button.id().to_owned())
            .collect();
        let sender = self.sender.clone();
        ToastManager::new(APP_ID)
            .on_activated(None, move |action| {
                let index = action
                    .as_ref()
                    .and_then(|action| action.arg.strip_prefix("cnox-"))
                    .and_then(|index| index.parse::<usize>().ok());
                let event = if let Some(button) = index.and_then(|index| buttons.get(index)) {
                    UserEvent::Action {
                        notification_id: id.clone(),
                        button_id: button.clone(),
                    }
                } else {
                    UserEvent::Read(id.clone())
                };
                let _ = sender.try_send(event);
            })
            .show(&toast)?;
        Ok(())
    }

    async fn remove(&mut self, id: &str) -> Result<()> {
        let _apartment = Apartment::new()?;
        ToastManager::new(APP_ID).remove(&tag(id))?;
        Ok(())
    }

    async fn open_url(&mut self, url: &str) -> Result<()> {
        let verb = wide("open");
        let url = wide(url);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        ensure!(
            result as isize > 32,
            "Default browser could not open the URL"
        );
        Ok(())
    }

    async fn view_text(&mut self, text: &str) -> Result<()> {
        let text = wide(text);
        std::thread::spawn(move || unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                wide("CNox notification").as_ptr(),
                MB_OK,
            );
        });
        Ok(())
    }

    fn status(&mut self, status: &str) {
        eprintln!("{status}");
    }
}
