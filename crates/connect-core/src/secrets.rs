use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::md5_hex;
use crate::error::ConnectError;

/// OS keyring service name used by Connect-R.
pub const KEYRING_SERVICE_NAME: &str = "connect-r";

/// Sensitive session credentials stored in the OS keyring (never in SQLite).
///
/// Notice `password_md5` is intentionally absent — user passwords and password
/// hashes are never persisted to disk or keyring.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSecrets {
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xmpp_password: Option<String>,
}

impl std::fmt::Debug for SessionSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionSecrets")
            .field("token", &"<redacted>")
            .field(
                "xmpp_password",
                &self.xmpp_password.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Abstract secret storage backend for session tokens and XMPP credentials.
pub trait SecretStore: Send + Sync {
    fn get_session_secrets(&self, account: &str) -> Result<Option<SessionSecrets>, ConnectError>;
    fn set_session_secrets(
        &self,
        account: &str,
        secrets: &SessionSecrets,
    ) -> Result<(), ConnectError>;
    fn delete_session_secrets(&self, account: &str) -> Result<(), ConnectError>;
}

/// Cross-platform OS keyring backend (Windows Credential Manager, macOS
/// Keychain, Linux Secret Service). Stores `token` and `xmpp_password` together
/// as a single JSON payload under service `"connect-r"` so updates are atomic.
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringSecretStore {
    pub fn new() -> Self {
        Self {
            service: KEYRING_SERVICE_NAME.to_string(),
        }
    }

    pub fn with_service(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn get_session_secrets(&self, account: &str) -> Result<Option<SessionSecrets>, ConnectError> {
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| ConnectError::Storage(format!("keyring init: {e}")))?;
        match entry.get_password() {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(None);
                }
                let parsed: SessionSecrets = serde_json::from_str(&raw).map_err(|e| {
                    ConnectError::Storage(format!(
                        "keyring payload parse failed (body redacted): {e}"
                    ))
                })?;
                Ok(Some(parsed))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(ConnectError::Storage(format!("keyring read: {e}"))),
        }
    }

    fn set_session_secrets(
        &self,
        account: &str,
        secrets: &SessionSecrets,
    ) -> Result<(), ConnectError> {
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| ConnectError::Storage(format!("keyring init: {e}")))?;
        let payload = serde_json::to_string(secrets)
            .map_err(|e| ConnectError::Storage(format!("keyring serialize: {e}")))?;
        entry
            .set_password(&payload)
            .map_err(|e| ConnectError::Storage(format!("keyring write: {e}")))
    }

    fn delete_session_secrets(&self, account: &str) -> Result<(), ConnectError> {
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| ConnectError::Storage(format!("keyring init: {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(ConnectError::Storage(format!("keyring delete: {e}"))),
        }
    }
}

/// Process-local in-memory secret store for `--demo`, `--smoke-check`, and
/// automated tests. Never touches the OS keyring.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<String, SessionSecrets>>,
}

impl std::fmt::Debug for MemorySecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.entries.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("MemorySecretStore")
            .field("entry_count", &count)
            .finish()
    }
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl SecretStore for MemorySecretStore {
    fn get_session_secrets(&self, account: &str) -> Result<Option<SessionSecrets>, ConnectError> {
        let guard = self
            .entries
            .lock()
            .map_err(|_| ConnectError::Storage("secret store mutex poisoned".to_string()))?;
        Ok(guard.get(account).cloned())
    }

    fn set_session_secrets(
        &self,
        account: &str,
        secrets: &SessionSecrets,
    ) -> Result<(), ConnectError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| ConnectError::Storage("secret store mutex poisoned".to_string()))?;
        guard.insert(account.to_string(), secrets.clone());
        Ok(())
    }

    fn delete_session_secrets(&self, account: &str) -> Result<(), ConnectError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| ConnectError::Storage("secret store mutex poisoned".to_string()))?;
        guard.remove(account);
        Ok(())
    }
}

fn normalize_path_for_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    #[cfg(windows)]
    {
        stripped.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.to_string()
    }
}

/// Derives the keyring account key for a SQLite DB path:
/// `"default"` for the standard per-user DB path, or `"profile:<12-hex>"` for
/// custom DB paths so multiple profiles never overwrite each other's secrets.
pub fn secret_account_for_db_path(db_path: &Path) -> String {
    let norm = normalize_path_for_key(db_path);
    let default_norm = normalize_path_for_key(&crate::default_db_path());
    if norm == default_norm {
        "default".to_string()
    } else {
        let hash = md5_hex(&norm);
        format!("profile:{}", &hash[..12])
    }
}
