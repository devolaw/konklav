//! Durable `state.v1` file: atomic replace (write temp → fsync → rename → fsync dir).
use pp_core::ports::Persist;
use pp_core::store::Store;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct FilePersist {
    path: PathBuf,
}

impl FilePersist {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl Persist for FilePersist {
    fn save(&mut self, json: &str) -> Result<(), String> {
        let dir = self.path.parent().ok_or("no parent dir")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        {
            let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            f.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

/// Missing file => fresh empty store. Unreadable/invalid => empty store with `load_failed`
/// (recovery needed; the bad file is kept aside as `.corrupt`, never silently overwritten).
pub fn load(path: &Path) -> Store {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let s = Store::from_json(&raw);
            if s.load_failed {
                let _ = std::fs::rename(path, path.with_extension("json.corrupt"));
            }
            s
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::empty(),
        Err(_) => Store::from_json("{unreadable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_core::model::Binding;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pp-fs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn save_then_load_round_trips_and_leaves_no_temp_file() {
        let d = dir("rt");
        let p = d.join("state.v1.json");
        let mut s = Store::empty();
        s.create_record(
            &Binding::hosted("c", "p", "t", "r"),
            "goal",
            "",
            "chair",
            0,
            1,
        );
        FilePersist::new(&p).save(&s.to_json()).unwrap();
        assert!(!p.with_extension("json.tmp").exists());
        let back = load(&p);
        assert!(!back.load_failed);
        assert_eq!(
            back.record(&Binding::hosted("c", "p", "t", "r"))
                .unwrap()
                .goal_id,
            "goal"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_file_is_a_fresh_store_not_a_failure() {
        let d = dir("missing");
        assert!(!load(&d.join("nope.json")).load_failed);
    }

    #[test]
    fn corrupt_file_is_recovery_needed_and_kept_aside() {
        let d = dir("bad");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("state.v1.json");
        std::fs::write(&p, "{ not json").unwrap();
        let s = load(&p);
        assert!(s.load_failed);
        assert!(p.with_extension("json.corrupt").exists() && !p.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn overwrite_replaces_atomically() {
        let d = dir("ow");
        let p = d.join("s.json");
        let mut fp = FilePersist::new(&p);
        fp.save("{\"a\":1}").unwrap();
        fp.save("{\"a\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"a\":2}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
