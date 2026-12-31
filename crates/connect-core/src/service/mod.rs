mod auth;
mod chats;
mod media;
mod messages;
mod tickets;
pub(crate) mod xmpp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use crate::api::ConnectApiClient;
use crate::diagnostics::{
    collect_host_check_targets, dedup_targets, probe_hosts_parallel, target_from_url,
    HostCheckResult, HostCheckTarget,
};
use crate::error::ConnectError;
use crate::import_session::{
    detect_original_connect_session, detect_original_connect_session_from_path,
    DetectedOriginalSession,
};
use crate::models::{ActiveSessionResponse, ChatMessage, ChatSummary, SessionState, SupportLineSummary};
use crate::secrets::{
    secret_account_for_db_path, KeyringSecretStore, SecretStore, SessionSecrets,
};
use crate::storage::LocalStore;
use crate::xmpp::{RealtimeEvent, XmppCommand};
use crate::DEFAULT_ROUTER_URL;

pub use messages::{
    extract_legacy_forward_body, format_legacy_forward_text, strip_legacy_forward_comment,
    target_xmpp_jid,
};
pub use tickets::expected_ticket_file_path;

/// Default period (days) for `GET v2/list/lines/?period=<days>` ("keep user in clients").
pub const DEFAULT_CLIENTS_PERIOD_DAYS: u32 = 60;

/// Normalizes a requested clients-list retention period to the supported
/// 1C-Connect server values (`7`, `30`, `60`, `90`), defaulting to `60`.
pub fn normalize_clients_period_days(days: u32) -> u32 {
    match days {
        7 | 30 | 60 | 90 => days,
        _ => DEFAULT_CLIENTS_PERIOD_DAYS,
    }
}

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
    clients_period_days: Arc<AtomicU32>,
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
            clients_period_days: Arc::new(AtomicU32::new(DEFAULT_CLIENTS_PERIOD_DAYS)),
        })
    }

    /// Returns the configured period (in days) passed to `GET v2/list/lines/?period=<days>`.
    pub fn clients_period_days(&self) -> u32 {
        self.clients_period_days.load(Ordering::Relaxed)
    }

    /// Updates the clients retention period (`7`, `30`, `60`, `90`; invalid values
    /// fall back to `60`) and returns the effective normalized value.
    pub fn set_clients_period_days(&self, days: u32) -> u32 {
        let normalized = normalize_clients_period_days(days);
        self.clients_period_days
            .store(normalized, Ordering::Relaxed);
        normalized
    }

    pub(super) fn set_session_endpoints(&self, endpoints: Vec<HostCheckTarget>) {
        if let Ok(mut guard) = self.session_endpoints.lock() {
            *guard = endpoints;
        }
    }

    /// Collects deduplicated diagnostic targets for the current session (or pre-login defaults).
    /// When authenticated and in-memory `session_endpoints` is empty (e.g. after app restart),
    /// restores persisted endpoints from SQLite.
    pub fn collect_diagnostic_targets(
        &self,
        fallback_router_url: Option<&str>,
    ) -> Vec<HostCheckTarget> {
        let session = self.load_saved_session().ok().flatten();
        let mut extra = self
            .session_endpoints
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if session.is_some() && extra.is_empty() {
            if let Ok(store) = self.lock_store() {
                if let Ok(persisted) = store.load_session_endpoints() {
                    if !persisted.is_empty() {
                        extra = persisted.clone();
                        self.set_session_endpoints(persisted);
                    }
                }
            }
        }
        collect_host_check_targets(session.as_ref(), &extra, fallback_router_url)
    }

    /// Collects diagnostic targets, optionally resolving route hosts (`rest`, `rda`)
    /// via `POST v1/connect/` when unauthenticated and a non-empty `login` is provided.
    /// Falls back cleanly to static hosts on error or empty login.
    pub async fn collect_diagnostic_targets_with_login(
        &self,
        fallback_router_url: Option<&str>,
        login: Option<&str>,
    ) -> Vec<HostCheckTarget> {
        let session = self.load_saved_session().ok().flatten();
        if session.is_some() {
            return self.collect_diagnostic_targets(fallback_router_url);
        }
        let mut targets = self.collect_diagnostic_targets(fallback_router_url);
        let Some(trimmed_login) = login.map(str::trim).filter(|s| !s.is_empty()) else {
            return targets;
        };
        let router = fallback_router_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_ROUTER_URL);
        if let Ok(Ok(route)) = tokio::time::timeout(
            Duration::from_secs(6),
            self.api.resolve_route(router, trimmed_login),
        )
        .await
        {
            if let Some(t) = target_from_url("REST API", &route.rest) {
                targets.push(t);
            }
            if let Some(t) = target_from_url("Удалённый доступ (RDA)", &route.rda) {
                targets.push(t);
            }
            targets = dedup_targets(targets);
        }
        targets
    }

    /// Probes all collected diagnostic endpoints in parallel.
    pub async fn run_host_diagnostics(
        &self,
        fallback_router_url: Option<&str>,
    ) -> Vec<HostCheckResult> {
        let targets = self.collect_diagnostic_targets(fallback_router_url);
        probe_hosts_parallel(targets).await
    }

    /// Probes diagnostic endpoints, optionally resolving route hosts for a pre-login `login`.
    pub async fn run_host_diagnostics_with_login(
        &self,
        fallback_router_url: Option<&str>,
        login: Option<&str>,
    ) -> Vec<HostCheckResult> {
        let targets = self
            .collect_diagnostic_targets_with_login(fallback_router_url, login)
            .await;
        probe_hosts_parallel(targets).await
    }

    /// Loads cached active sessions from SQLite for offline fallback display
    /// (live session tokens are always redacted when persisted).
    pub fn load_cached_active_sessions(&self) -> Result<Vec<ActiveSessionResponse>, ConnectError> {
        self.lock_store()?.load_cached_active_sessions()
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

