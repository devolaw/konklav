//! Exclusive owner lock. Only the process holding it may make automatic decisions; the OS drops
//! the lock when the process dies (including SIGKILL), so there is no stale-lock cleanup.
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("another Konklav process owns this data directory (pid {0})")]
    Held(String),
    #[error("lock io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
pub struct OwnerLock {
    _file: File,
}

impl OwnerLock {
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match f.try_lock() {
            Ok(()) => {
                f.set_len(0)?;
                write!(f, "{}", std::process::id())?;
                f.sync_all()?;
                Ok(Self { _file: f })
            }
            Err(TryLockError::WouldBlock) => {
                let pid = std::fs::read_to_string(path).unwrap_or_default();
                Err(LockError::Held(if pid.trim().is_empty() {
                    "unknown".into()
                } else {
                    pid.trim().into()
                }))
            }
            Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("pp-lock-{}-{name}", std::process::id()))
    }

    #[test]
    fn second_acquire_is_refused_until_the_first_is_dropped() {
        let p = tmp("a.lock");
        let _ = std::fs::remove_file(&p);
        let first = OwnerLock::acquire(&p).expect("first");
        match OwnerLock::acquire(&p) {
            Err(LockError::Held(pid)) => assert_eq!(pid, std::process::id().to_string()),
            other => panic!("expected Held, got {other:?}"),
        }
        drop(first);
        OwnerLock::acquire(&p).expect("free after drop");
        let _ = std::fs::remove_file(&p);
    }
}
