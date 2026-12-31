mod chats;
mod messages;
mod schema;
mod session;
mod tickets;

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tracing::warn;

use crate::error::ConnectError;

pub struct LocalStore {
    conn: Connection,
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn protect_db_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar_os = db_path.as_os_str().to_os_string();
        sidecar_os.push(suffix);
        let sidecar = PathBuf::from(sidecar_os);
        if std::fs::symlink_metadata(&sidecar).is_ok() {
            if let Err(err) = crate::apply_owner_only_dacl(&sidecar) {
                warn!(
                    path = %sidecar.display(),
                    error = %err,
                    "Failed to apply owner-only DACL to SQLite sidecar file"
                );
            }
        }
    }
}

impl LocalStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, ConnectError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent() {
            if !parent.as_os_str().is_empty() {
                let existed_before = std::fs::symlink_metadata(parent).is_ok();
                if !existed_before {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| ConnectError::Storage(format!("create_dir_all: {e}")))?;
                }
                let is_default_dir = paths_refer_to_same_dir(parent, &crate::default_data_dir());
                if !existed_before || is_default_dir {
                    if let Err(err) = crate::apply_owner_only_dacl(parent) {
                        warn!(path = %parent.display(), error = %err, "Failed to apply owner-only DACL to data directory");
                    }
                }
                crate::import_session::cleanup_orphaned_import_snapshots_in(
                    &parent.join("import_snapshots"),
                );
            }
        }

        let conn = Connection::open(path_ref)
            .map_err(|e| ConnectError::Storage(format!("open sqlite: {e}")))?;

        conn.pragma_update(None, "busy_timeout", 5000)
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        conn.pragma_update(None, "secure_delete", "ON")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        if let Err(err) = crate::apply_owner_only_dacl(path_ref) {
            warn!(path = %path_ref.display(), error = %err, "Failed to apply owner-only DACL to database file");
        }
        protect_db_sidecars(path_ref);

        let store = Self { conn };
        store.init_schema()?;
        // Ensure any -wal / -shm sidecars materialized during schema initialization are also protected.
        protect_db_sidecars(path_ref);
        Ok(store)
    }

}
