use cnox_protocol::{Envelope, NotificationInput, Platform};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Data {
    pub keys: BTreeMap<String, Key>,
    pub devices: BTreeMap<String, Device>,
    pub pools: BTreeMap<String, Pool>,
    pub invites: BTreeMap<String, Invite>,
    pub notifications: BTreeMap<String, Notification>,
    pub callbacks: BTreeMap<String, Callback>,
    pub services: BTreeMap<String, Service>,
    pub sequence: u64,
    #[serde(default)]
    pub revision: u64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Key {
    pub owner: String,
    pub scopes: BTreeSet<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub name: String,
    pub platform: Platform,
    pub os_version: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub registered_at: u64,
    pub last_seen: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub digest: String,
    pub queue: BTreeMap<u64, Envelope>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Pool {
    pub owner: String,
    pub name: String,
    pub description: String,
    pub platforms: Vec<Platform>,
    pub members: BTreeMap<String, Membership>,
    pub bans: BTreeSet<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Membership {
    pub joined_at: u64,
    pub managed_by: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Invite {
    pub pool_id: String,
    pub expires_at: u64,
    pub remaining: u32,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Notification {
    pub owner: String,
    pub input: NotificationInput,
    pub created_at: u64,
    pub expires_at: u64,
    pub revoked_at: Option<u64>,
    pub targets: BTreeMap<String, Delivery>,
    pub idempotency: Option<String>,
    pub fingerprint: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Delivery {
    pub pool_id: String,
    pub delivered: bool,
    pub read: bool,
    pub removed: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Callback {
    pub owner: String,
    pub device_id: String,
    pub expires_at: u64,
    pub event: Envelope,
    pub finished: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Service {
    pub owner: String,
    pub name: String,
    pub description: String,
    pub permissions: BTreeSet<String>,
    pub enrollments: BTreeMap<String, ManagedConfig>,
    pub invites: BTreeMap<String, (u64, u32)>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ManagedConfig {
    pub version: u64,
    pub acknowledged: u64,
    pub pools: BTreeSet<String>,
    pub groups: BTreeSet<String>,
}
