//! Single-writer, checksummed, atomic snapshot storage.
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const SCHEMA: &[u8] = b"CNOX-SNAPSHOT-1\n";
const LIMIT: u64 = 64 * 1024 * 1024;

pub struct Store {
    directory: PathBuf,
    _lock: File,
}

impl Store {
    pub fn open(directory: impl AsRef<Path>) -> Result<Self> {
        let directory = directory.as_ref().to_owned();
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("writer.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock).context("storage already has a writer")?;
        Ok(Self {
            directory,
            _lock: lock,
        })
    }

    pub fn load<T: DeserializeOwned + Default>(&self) -> Result<T> {
        if !self.directory.join("state.cnox").try_exists()? {
            return Ok(T::default());
        }
        self.load_required()
    }

    pub fn initialize<T: Serialize>(&self, state: &T) -> Result<()> {
        ensure!(
            !self.directory.join("state.cnox").try_exists()?,
            "destination already contains a snapshot"
        );
        self.save(state)
    }

    pub fn load_required<T: DeserializeOwned>(&self) -> Result<T> {
        let path = self.directory.join("state.cnox");
        ensure!(
            fs::metadata(&path)?.len() <= LIMIT,
            "snapshot exceeds storage limit"
        );
        let bytes = fs::read(path)?;
        let payload = bytes
            .strip_prefix(SCHEMA)
            .context("unsupported snapshot schema")?;
        let (checksum, payload) = payload.split_at_checked(32).context("truncated checksum")?;
        ensure!(
            checksum == Sha256::digest(payload).as_slice(),
            "snapshot checksum mismatch"
        );
        Ok(serde_json::from_slice(payload)?)
    }

    pub fn encode<T: Serialize>(state: &T) -> Result<Vec<u8>> {
        let payload = serde_json::to_vec(state)?;
        ensure!(
            payload.len() as u64 + SCHEMA.len() as u64 + 32 <= LIMIT,
            "storage limit reached"
        );
        Ok(payload)
    }

    pub fn save<T: Serialize>(&self, state: &T) -> Result<()> {
        self.save_encoded(&Self::encode(state)?)
    }

    pub fn save_encoded(&self, payload: &[u8]) -> Result<()> {
        ensure!(
            payload.len() as u64 + SCHEMA.len() as u64 + 32 <= LIMIT,
            "storage limit reached"
        );
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)?;
        temporary.write_all(SCHEMA)?;
        temporary.write_all(&Sha256::digest(payload))?;
        temporary.write_all(payload)?;
        temporary.as_file().sync_all()?;
        #[cfg(unix)]
        let directory = File::open(&self.directory)?;
        temporary.persist(self.directory.join("state.cnox"))?;
        #[cfg(unix)]
        if let Err(error) = directory.sync_all() {
            // The rename is already visible. Fail closed instead of continuing
            // with potentially divergent memory and disk state.
            eprintln!("CNox storage directory sync failed: {error}");
            std::process::abort();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_lock_recovery_and_corruption_detection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path())?;
        assert!(Store::open(temp.path()).is_err());
        store.save(&vec![1, 2, 3])?;
        drop(store);
        let store = Store::open(temp.path())?;
        assert_eq!(store.load::<Vec<u8>>()?, [1, 2, 3]);
        let path = temp.path().join("state.cnox");
        let mut bytes = fs::read(&path)?;
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(path, bytes)?;
        assert!(store.load::<Vec<u8>>().is_err());
        Ok(())
    }
}

mod journal;
pub use journal::Journal;
