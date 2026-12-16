use anyhow::{Context, Result, ensure};
use cnox_storage::{Journal, Store};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, sync::Mutex};

use crate::model::{Callback, Data, Device, Invite, Key, Notification, Pool, Service};

pub struct DurableStore {
    snapshot: Store,
    journal: Mutex<Journal>,
}

type Changes<T> = BTreeMap<String, Option<T>>;

#[derive(Serialize, Deserialize)]
struct Delta {
    revision: u64,
    sequence: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    keys: Changes<Key>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    devices: Changes<Device>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pools: Changes<Pool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    invites: Changes<Invite>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    notifications: Changes<Notification>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    callbacks: Changes<Callback>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    services: Changes<Service>,
}

fn diff<T: Clone + PartialEq>(old: &BTreeMap<String, T>, new: &BTreeMap<String, T>) -> Changes<T> {
    let mut updates = BTreeMap::new();
    for (id, after) in new {
        if old.get(id) != Some(after) {
            updates.insert(id.clone(), Some(after.clone()));
        }
    }
    for id in old.keys() {
        if !new.contains_key(id) {
            updates.insert(id.clone(), None);
        }
    }
    updates
}

fn merge<T>(map: &mut BTreeMap<String, T>, delta: Changes<T>) {
    for (key, value) in delta {
        if let Some(value) = value {
            map.insert(key, value);
        } else {
            map.remove(&key);
        }
    }
}

impl Delta {
    fn between(old: &Data, new: &Data) -> Self {
        Self {
            revision: new.revision,
            sequence: new.sequence,
            keys: diff(&old.keys, &new.keys),
            devices: diff(&old.devices, &new.devices),
            pools: diff(&old.pools, &new.pools),
            invites: diff(&old.invites, &new.invites),
            notifications: diff(&old.notifications, &new.notifications),
            callbacks: diff(&old.callbacks, &new.callbacks),
            services: diff(&old.services, &new.services),
        }
    }

    fn apply(self, data: &mut Data) -> Result<()> {
        if self.revision <= data.revision {
            return Ok(());
        }
        ensure!(
            data.revision.checked_add(1) == Some(self.revision),
            "journal revision is not contiguous"
        );
        ensure!(
            self.sequence >= data.sequence,
            "journal event sequence moved backwards"
        );
        data.revision = self.revision;
        data.sequence = self.sequence;
        merge(&mut data.keys, self.keys);
        merge(&mut data.devices, self.devices);
        merge(&mut data.pools, self.pools);
        merge(&mut data.invites, self.invites);
        merge(&mut data.notifications, self.notifications);
        merge(&mut data.callbacks, self.callbacks);
        merge(&mut data.services, self.services);
        Ok(())
    }
}

impl DurableStore {
    pub fn open(path: impl AsRef<Path>, required: bool) -> Result<(Self, Data)> {
        let snapshot = Store::open(path)?;
        let mut data: Data = if required {
            snapshot.load_required()?
        } else {
            snapshot.load()?
        };
        let mut journal = Journal::open(&snapshot)?;
        journal
            .replay(|delta: Delta| delta.apply(&mut data))
            .context("recovering server journal")?;
        Ok((
            Self {
                snapshot,
                journal: Mutex::new(journal),
            },
            data,
        ))
    }

    pub fn commit(&self, old: &Data, new: &mut Data) -> Result<()> {
        if old == new {
            return Ok(());
        }
        new.revision = old
            .revision
            .checked_add(1)
            .context("storage revision exhausted")?;
        // Check that the resulting state remains compactable within the snapshot limit.
        let snapshot = Store::encode(new)?;
        let record = Journal::encode(&Delta::between(old, new))?;
        let mut journal = self.journal.lock().unwrap();
        // Establish a base snapshot on the first commit. Subsequent compactions
        // commit the replacement before clearing any journal records it covers.
        if old.revision == 0 || new.revision.is_multiple_of(256) || !journal.can_append(&record) {
            self.snapshot.save_encoded(&snapshot)?;
            reset(&mut journal);
        } else {
            journal.append(&record)?;
        }
        Ok(())
    }

    pub fn checkpoint(&self, data: &Data) -> Result<()> {
        let mut journal = self.journal.lock().unwrap();
        self.snapshot.save(data)?;
        reset(&mut journal);
        Ok(())
    }
}

fn reset(journal: &mut Journal) {
    // A crash before truncation is safe because the installed snapshot already
    // covers these records. Stop if the filesystem cannot clear the journal.
    if let Err(error) = journal.reset() {
        eprintln!("CNox could not reset a checkpointed journal: {error}");
        std::process::abort();
    }
}
