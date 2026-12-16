use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

pub const VERSION: u8 = 1;
pub const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub v: u8,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

impl Envelope {
    pub fn new(op: &str, data: Value) -> Self {
        Self {
            v: VERSION,
            op: op.into(),
            seq: None,
            data,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Android,
    Linux,
    Windows,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Critical,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Button {
    Link {
        id: String,
        text: String,
        url: String,
    },
    Callback {
        id: String,
        text: String,
        callback_id: String,
        #[serde(default)]
        data: Value,
    },
    ViewText {
        id: String,
        text: String,
        content: String,
    },
}

impl Button {
    pub fn id(&self) -> &str {
        match self {
            Self::Link { id, .. } | Self::Callback { id, .. } | Self::ViewText { id, .. } => id,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Link { text, .. } | Self::Callback { text, .. } | Self::ViewText { text, .. } => {
                text
            }
        }
    }

    pub fn valid(&self) -> bool {
        !self.id().is_empty()
            && self.id().len() <= 64
            && !self.label().is_empty()
            && self.label().len() <= 128
            && match self {
                Self::Link { url, .. } => web_url(url),
                Self::Callback {
                    callback_id, data, ..
                } => {
                    !callback_id.is_empty()
                        && callback_id.len() <= 128
                        && data.to_string().len() <= 2048
                }
                Self::ViewText { content, .. } => content.len() <= 8192,
            }
    }
}

pub fn web_url(value: &str) -> bool {
    value.len() <= 2048
        && Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "https" | "http")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

pub fn server_url(value: &str, insecure: bool) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let loopback = match url.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(host) => host == "localhost",
    };
    (url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && (url.scheme() == "https" || (insecure && loopback && url.scheme() == "http")))
        .then_some(url)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Targets {
    #[default]
    All,
    Devices {
        device_ids: Vec<String>,
    },
    Platform {
        platform: Platform,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NotificationInput {
    #[serde(default)]
    pub pool_id: Option<String>,
    #[serde(default)]
    pub pool_ids: Vec<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub targets: Targets,
    #[serde(default)]
    pub buttons: Vec<Button>,
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub silent: bool,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub grouping_key: Option<String>,
    #[serde(default)]
    pub deduplication_key: Option<String>,
    #[serde(default)]
    pub sound: Option<bool>,
    #[serde(default)]
    pub vibration: Option<bool>,
}
