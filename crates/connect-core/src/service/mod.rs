mod auth;
mod chats;
mod media;
mod messages;
mod tickets;
mod xmpp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use crate::api::ConnectApiClient;
use crate::diagnostics::{
    collect_host_check_targets, probe_hosts_parallel, HostCheckResult, HostCheckTarget,
};
use crate::error::ConnectError;
use crate::import_session::{
    detect_original_connect_session, detect_original_connect_session_from_path,
    DetectedOriginalSession,
};
use crate::models::{ChatMessage, ChatSummary, SessionState, SupportLineSummary};
use crate::secrets::{
    secret_account_for_db_path, KeyringSecretStore, SecretStore, SessionSecrets,
};
use crate::storage::LocalStore;
use crate::xmpp::{RealtimeEvent, XmppCommand};

pub use messages::{
    extract_legacy_forward_body, format_legacy_forward_text, strip_legacy_forward_comment,
    target_xmpp_jid,
};
pub use tickets::expected_ticket_file_path;

/// Defensive client-side upload size ceiling (100 MiB) to prevent reading
/// multi-gigabyte files into RAM before the server can return HTTP 413.
pub const MAX_UPLOAD_FILE_BYTES: u64 = 100 * 1024 * 1024;

struct XmppHandle {
    shutdown_tx: watch::Sender<bool>,
    cmd_tx: UnboundedSender<XmppCommand>,
    task: tokio::task::JoinHandle<()>,
}

impl XmppHandle {
    fn stop(self) {
        let _ = self.shutdown_tx.send(true);
        self.task.abort();
    }
}

type RealtimeSink = (tokio::runtime::Handle, UnboundedSender<RealtimeEvent>);
type OriginalSettingsOverride = (PathBuf, Option<PathBuf>);

#[derive(Default)]
struct RealtimeState {
    handle: Option<XmppHandle>,
    sink: Option<RealtimeSink>,
}

#[derive(Clone)]
pub struct ConnectService {
    api: ConnectApiClient,
    store: Arc<Mutex<LocalStore>>,
    secret_store: Arc<dyn SecretStore>,
    secret_account: String,
    /// In-memory session used when `remember_me == false` so credentials/tokens
    /// are never persisted to SQLite or OS keyring.
    volatile_session: Arc<Mutex<Option<SessionState>>>,
    reauth_lock: Arc<tokio::sync::Mutex<()>>,
    session_gen: Arc<AtomicU64>,
    realtime: Arc<Mutex<RealtimeState>>,
    original_settings_override: Arc<Mutex<Option<OriginalSettingsOverride>>>,
    session_endpoints: Arc<Mutex<Vec<HostCheckTarget>>>,
}


impl ConnectService {
    /// Opens a service backed by SQLite cache at `db_path` and the platform OS
    /// keyring ([`KeyringSecretStore`]) for session secrets.
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, ConnectError> {
        Self::open_with_secret_store(db_path, Arc::new(KeyringSecretStore::new()))
    }

    /// Opens a service with an explicit [`SecretStore`] backend (e.g.
    /// [`crate::MemorySecretStore`] for `--demo`, `--smoke-check`, or tests).
    pub fn open_with_secret_store<P: AsRef<Path>>(
        db_path: P,
        secret_store: Arc<dyn SecretStore>,
    ) -> Result<Self, ConnectError> {
        let api = ConnectApiClient::new()?;
        let store = LocalStore::open(&db_path)?;
        let secret_account = secret_account_for_db_path(db_path.as_ref());
        Ok(Self {
            api,
            store: Arc::new(Mutex::new(store)),
            secret_store,
            secret_account,
            volatile_session: Arc::new(Mutex::new(None)),
            reauth_lock: Arc::new(tokio::sync::Mutex::new(())),
            session_gen: Arc::new(AtomicU64::new(0)),
            realtime: Arc::new(Mutex::new(RealtimeState::default())),
            original_settings_override: Arc::new(Mutex::new(None)),
            session_endpoints: Arc::new(Mutex::new(Vec::new())),
        })
    }

    pub(super) fn set_session_endpoints(&self, endpoints: Vec<HostCheckTarget>) {
        if let Ok(mut guard) = self.session_endpoints.lock() {
            *guard = endpoints;
        }
    }

    /// Collects deduplicated diagnostic targets for the current session (or pre-login defaults).
    pub fn collect_diagnostic_targets(
        &self,
        fallback_router_url: Option<&str>,
    ) -> Vec<HostCheckTarget> {
        let session = self.load_saved_session().ok().flatten();
        let extra = self
            .session_endpoints
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        collect_host_check_targets(session.as_ref(), &extra, fallback_router_url)
    }

    /// Probes all collected diagnostic endpoints in parallel.
    pub async fn run_host_diagnostics(
        &self,
        fallback_router_url: Option<&str>,
    ) -> Vec<HostCheckResult> {
        let targets = self.collect_diagnostic_targets(fallback_router_url);
        probe_hosts_parallel(targets).await
    }

    /// Returns the derived secret-store account identifier for this DB path.
    pub fn secret_account(&self) -> &str {
        &self.secret_account
    }

    /// Overrides the paths used when detecting an original 1C-Connect Desktop
    /// session (`shared.settings` and optional `process.lock`). Primarily for
    /// deterministic tests isolated from the host machine's `%APPDATA%`.
    pub fn set_original_settings_override(
        &self,
        shared_settings: PathBuf,
        process_lock: Option<PathBuf>,
    ) {
        if let Ok(mut guard) = self.original_settings_override.lock() {
            *guard = Some((shared_settings, process_lock));
        }
    }

    pub async fn detect_original_session(&self) -> Result<Option<DetectedOriginalSession>, ConnectError> {
        let override_paths = self
            .original_settings_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        tokio::task::spawn_blocking(move || match override_paths {
            Some((settings_path, lock_path)) => {
                detect_original_connect_session_from_path(&settings_path, lock_path.as_deref())
            }
            None => detect_original_connect_session(),
        })
        .await
        .map_err(|e| ConnectError::Storage(format!("detect_original_session join: {e}")))?
    }

    fn lock_store(&self) -> Result<std::sync::MutexGuard<'_, LocalStore>, ConnectError> {
        self.store
            .lock()
            .map_err(|_| ConnectError::Storage("store mutex poisoned".to_string()))
    }

    async fn with_store_blocking<F, T>(&self, f: F) -> Result<T, ConnectError>
    where
        F: FnOnce(&mut LocalStore) -> Result<T, ConnectError> + Send + 'static,
        T: Send + 'static,
    {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = store
                .lock()
                .map_err(|_| ConnectError::Storage("store mutex poisoned".to_string()))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| ConnectError::Storage(format!("storage task join: {e}")))?
    }

    pub(super) fn set_volatile_session(&self, session: Option<SessionState>) {
        if let Ok(mut guard) = self.volatile_session.lock() {
            *guard = session;
        }
    }

    pub(super) fn get_volatile_session(&self) -> Option<SessionState> {
        self.volatile_session.lock().ok().and_then(|g| g.clone())
    }

    pub(super) fn load_session_with_store(
        &self,
        store: &LocalStore,
    ) -> Result<Option<SessionState>, ConnectError> {
        if let Some(sess) = self.get_volatile_session() {
            return Ok(Some(sess));
        }
        let Some(mut sess) = store.load_session()? else {
            return Ok(None);
        };
        let has_legacy_secrets = !sess.token.trim().is_empty()
            || !sess.xmpp_password.trim().is_empty()
            || sess
                .password_md5
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);

        if !sess.remember_me {
            if has_legacy_secrets {
                let _ = store.scrub_session_secrets();
            }
            return Ok(None);
        }

        let existing_secrets = self.secret_store.get_session_secrets(&self.secret_account)?;
        let active_secrets = if has_legacy_secrets {
            if existing_secrets.is_none() && !sess.token.trim().is_empty() {
                let migrated = SessionSecrets {
                    token: sess.token.clone(),
                    xmpp_password: non_empty_opt(&sess.xmpp_password),
                };
                self.secret_store
                    .set_session_secrets(&self.secret_account, &migrated)?;
                store.scrub_session_secrets()?;
                Some(migrated)
            } else {
                store.scrub_session_secrets()?;
                existing_secrets
            }
        } else {
            existing_secrets
        };

        sess.password_md5 = None;
        let Some(secrets) = active_secrets else {
            return Ok(None);
        };
        if secrets.token.trim().is_empty() {
            return Ok(None);
        }
        sess.token = secrets.token;
        sess.xmpp_password = secrets.xmpp_password.unwrap_or_default();
        Ok(Some(sess))
    }

    pub fn load_saved_session(&self) -> Result<Option<SessionState>, ConnectError> {
        if let Some(sess) = self.get_volatile_session() {
            return Ok(Some(sess));
        }
        let store = self.lock_store()?;
        self.load_session_with_store(&store)
    }

    pub fn load_cached_chats(&self) -> Result<Vec<ChatSummary>, ConnectError> {
        self.lock_store()?.load_chats()
    }

    pub fn load_cached_messages(&self, chat_key: &str) -> Result<Vec<ChatMessage>, ConnectError> {
        self.lock_store()?.load_messages(chat_key)
    }

    pub fn load_cached_agents(&self) -> Result<HashMap<String, String>, ConnectError> {
        self.lock_store()?.load_agents_map()
    }

    pub fn load_cached_support_lines(&self) -> Result<Vec<SupportLineSummary>, ConnectError> {
        self.lock_store()?.load_support_lines()
    }

}

fn non_empty_opt(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

