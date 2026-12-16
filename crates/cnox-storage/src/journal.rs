use crate::Store;
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

const MARKER: [u8; 4] = *b"CNJ1";
const HEADER: usize = 44;
pub const JOURNAL_LIMIT: u64 = 16 * 1024 * 1024;

pub struct Journal {
    file: File,
    length: u64,
}

impl Journal {
    /// The snapshot store must hold its directory writer lock until this journal is closed.
    pub fn open(store: &Store) -> Result<Self> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let path = store.directory.join("journal.cnox");
        let exists = path.try_exists()?;
        let file = options.open(path)?;
        let length = file.metadata()?.len();
        ensure!(length <= JOURNAL_LIMIT, "journal exceeds storage limit");
        if !exists {
            file.sync_all()?;
            #[cfg(unix)]
            File::open(&store.directory)?.sync_all()?;
        }
        Ok(Self { file, length })
    }

    pub fn replay<T: DeserializeOwned>(
        &mut self,
        mut apply: impl FnMut(T) -> Result<()>,
    ) -> Result<()> {
        self.file.rewind()?;
        let mut valid = 0;
        while valid < self.length {
            if self.length - valid < HEADER as u64 {
                break;
            }
            let mut header = [0; HEADER];
            self.file.read_exact(&mut header)?;
            ensure!(
                header[..4] == MARKER,
                "unsupported or corrupt journal frame"
            );
            let length = u32::from_le_bytes(header[4..8].try_into().unwrap());
            let inverse = u32::from_le_bytes(header[8..12].try_into().unwrap());
            ensure!(
                length == !inverse
                    && length != 0
                    && u64::from(length) <= JOURNAL_LIMIT - HEADER as u64,
                "corrupt journal frame length"
            );
            let end = valid + HEADER as u64 + u64::from(length);
            if end > self.length {
                break;
            }
            let mut payload = vec![0; length as usize];
            self.file.read_exact(&mut payload)?;
            ensure!(
                header[12..] == Sha256::digest(&payload)[..],
                "journal frame checksum mismatch"
            );
            apply(serde_json::from_slice(&payload).context("invalid journal payload")?)?;
            valid = end;
        }
        if valid < self.length {
            self.truncate(valid)
                .context("recovering incomplete journal tail")?;
        }
        Ok(())
    }

    pub fn can_append(&self, payload: &[u8]) -> bool {
        self.length
            .saturating_add(HEADER as u64 + payload.len() as u64)
            <= JOURNAL_LIMIT
    }

    pub fn encode<T: Serialize>(record: &T) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(record)?)
    }

    pub fn append(&mut self, payload: &[u8]) -> Result<()> {
        ensure!(
            !payload.is_empty() && self.can_append(payload),
            "journal capacity exceeded"
        );
        let length = payload.len() as u32;
        let mut header = [0; HEADER];
        header[..4].copy_from_slice(&MARKER);
        header[4..8].copy_from_slice(&length.to_le_bytes());
        header[8..12].copy_from_slice(&(!length).to_le_bytes());
        header[12..].copy_from_slice(&Sha256::digest(payload));
        self.file.seek(SeekFrom::Start(self.length))?;
        if let Err(error) = self
            .file
            .write_all(&header)
            .and_then(|_| self.file.write_all(payload))
            .and_then(|_| self.file.sync_all())
        {
            if let Err(recovery) = self.truncate(self.length) {
                eprintln!("CNox could not recover a failed journal append: {recovery}");
                std::process::abort();
            }
            return Err(error.into());
        }
        self.length += HEADER as u64 + u64::from(length);
        Ok(())
    }

    pub fn reset(&mut self) -> Result<()> {
        self.truncate(0)
    }

    fn truncate(&mut self, length: u64) -> Result<()> {
        self.file.set_len(length)?;
        self.length = length;
        self.file.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_tail_recovers_and_checksum_failure_stops_recovery() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut journal = Journal::open(&store)?;
        journal.append(&Journal::encode(&42u64)?)?;
        let committed = journal.length;
        journal.append(&Journal::encode(&84u64)?)?;
        journal.file.set_len(journal.length - 1)?;
        drop(journal);

        let mut journal = Journal::open(&store)?;
        let mut recovered = Vec::new();
        journal.replay(|record: u64| {
            recovered.push(record);
            Ok(())
        })?;
        assert_eq!(recovered, [42]);
        assert_eq!(journal.length, committed);
        journal.append(&Journal::encode(&126u64)?)?;
        journal.file.seek(SeekFrom::Start(HEADER as u64))?;
        journal.file.write_all(b"9")?;
        assert!(journal.replay(|_: u64| Ok(())).is_err());
        Ok(())
    }
}
