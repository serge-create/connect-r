mod chats;
mod messages;
mod schema;
mod session;
mod tickets;

use std::path::Path;

use rusqlite::Connection;

use crate::error::ConnectError;

pub struct LocalStore {
    conn: Connection,
}

impl LocalStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, ConnectError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| ConnectError::Storage(format!("create_dir_all: {e}")))?;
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

        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

}
