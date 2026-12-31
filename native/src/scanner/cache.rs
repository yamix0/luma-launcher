//! Disposable scan inputs. Selection, credentials and library records never enter this DB.
use crate::files::{self, FileId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{cell::Cell, fs, os::windows::fs::MetadataExt, path::Path, time::Duration};

#[derive(Default)]
pub struct Cache {
    db: Option<Connection>,
    hits: Cell<usize>,
    misses: Cell<usize>,
    failed: Cell<bool>,
}

fn stamp(path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !files::real(&meta) {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}",
        meta.creation_time(),
        meta.last_write_time(),
        meta.file_size(),
        meta.file_attributes()
    ))
}

impl Cache {
    pub fn open(folder: &Path) -> Self {
        let db = Self::connect(folder).ok();
        Self {
            failed: Cell::new(db.is_none()),
            db,
            ..Default::default()
        }
    }
    fn connect(folder: &Path) -> rusqlite::Result<Connection> {
        fs::create_dir_all(folder).map_err(|_| rusqlite::Error::InvalidPath(folder.to_owned()))?;
        let db = Connection::open(folder.join("discovery.db"))?;
        db.busy_timeout(Duration::from_millis(60))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF;
            PRAGMA cache_size=-1024;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS scan_v1(
              kind TEXT NOT NULL,path TEXT NOT NULL,stamp TEXT NOT NULL,
              data BLOB NOT NULL,created INTEGER NOT NULL,
              PRIMARY KEY(kind,path)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS age_v1 ON scan_v1(created);
            BEGIN;
            DELETE FROM scan_v1 WHERE created < unixepoch()-1209600;",
        )?;
        Ok(db)
    }

    // Cache only a complete, successful read with stable metadata. Never cache failures.
    pub(crate) fn memo<T: Serialize + DeserializeOwned>(
        &self,
        kind: &str,
        path: &Path,
        load: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        let Some(db) = self.db.as_ref().filter(|_| !self.failed.get()) else {
            return load();
        };
        let Some(name) = path.to_str() else {
            return load();
        };
        let before = stamp(path)?;
        let lookup = db
            .prepare_cached(
                "SELECT data FROM scan_v1
                 WHERE kind=? AND path=? AND stamp=? AND length(data)<=1048576",
            )
            .and_then(|mut q| {
                q.query_row(params![kind, name, before], |r| r.get::<_, Vec<u8>>(0))
                    .optional()
            });
        match lookup {
            Ok(Some(data)) => {
                if let Ok(v) = serde_json::from_slice(&data) {
                    self.hits.set(self.hits.get() + 1);
                    return Some(v);
                }
            }
            Err(_) => {
                self.failed.set(true);
                return load();
            }
            _ => {}
        }
        self.misses.set(self.misses.get() + 1);
        let value = load()?;
        if let Ok(data) = serde_json::to_vec(&value) {
            if data.len() <= 1_048_576
                && stamp(path).as_ref() == Some(&before)
                && db
                    .prepare_cached("INSERT OR REPLACE INTO scan_v1 VALUES(?,?,?,?,unixepoch())")
                    .and_then(|mut q| q.execute(params![kind, name, before, data]))
                    .is_err()
            {
                self.failed.set(true);
            }
        }
        Some(value)
    }

    pub(crate) fn executable(&self, path: &Path) -> Option<Option<FileId>> {
        self.memo("exe", path, || files::executable(path))
    }

    pub fn finish(self) -> Value {
        let enabled = self
            .db
            .is_some_and(|db| !self.failed.get() && db.execute_batch("COMMIT").is_ok());
        json!({"enabled":enabled,"hits":self.hits.get(),"misses":self.misses.get()})
    }
}
