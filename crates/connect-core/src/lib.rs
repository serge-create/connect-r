use std::path::PathBuf;

pub mod api;
pub mod diagnostics;
pub mod error;
pub mod import_session;
pub mod models;
pub mod secrets;
pub mod service;
pub mod storage;
pub mod tickets;
pub mod xmpp;

pub const DEFAULT_ROUTER_URL: &str = "https://router.1c-connect.com/";
pub const APP_VERSION: &str = "5.5.6.2489";
pub const CLIENT_MODE: &str = "Work";
pub const APP_TYPE_WINDOWS: i32 = 1;
pub const USER_AGENT: &str = "Connect V (WINDOWS amd64) 5.5.6.2489 Windows";
#[deprecated(note = "use default_db_path() instead")]
pub const DEFAULT_DB_PATH: &str = "connect.db";

/// Resolves the per-user application data directory:
/// `CONNECT_DATA_DIR` -> `%LOCALAPPDATA%\ConnectR` -> `.`.
pub fn default_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CONNECT_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let trimmed = local.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("ConnectR");
        }
    }
    PathBuf::from(".")
}

/// Resolves the default SQLite cache/session DB path:
/// `CONNECT_DB_PATH` -> `<default_data_dir()>\connect.db`.
pub fn default_db_path() -> PathBuf {
    if let Ok(path) = std::env::var("CONNECT_DB_PATH") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_data_dir().join("connect.db")
}

pub use api::{
    fs_base_url, md5_bytes_hex, md5_hex, normalize_base_url, should_attach_auth, xmpp_ws_url,
    ConnectApiClient, ProgressCallback, DEFAULT_MAX_DOWNLOAD_BYTES,
};
pub use diagnostics::{
    collect_host_check_targets, extract_targets_from_servers, format_diagnostics_log,
    probe_hosts_parallel, probe_single_host, sanitize_log_detail, target_from_url,
    HostCheckProtocol, HostCheckResult, HostCheckStatus, HostCheckTarget, DEFAULT_DOWNLOAD_URL,
    DEFAULT_UPDATES_URL,
};
pub use error::ConnectError;
pub use secrets::{
    secret_account_for_db_path, KeyringSecretStore, MemorySecretStore, SecretStore, SessionSecrets,
    KEYRING_SERVICE_NAME,
};
#[cfg(any(test, feature = "test-utils"))]
pub use import_session::count_encrypted_sqlite3mc_tables;
#[doc(hidden)]
pub use import_session::write_encrypted_test_shared_settings;
pub use import_session::{
    default_original_process_lock_path, default_original_shared_settings_path,
    detect_original_connect_session, detect_original_connect_session_from_path,
    is_original_connect_running, is_process_lock_held, DetectedOriginalSession,
};
pub use models::{
    extract_raw_message, is_bidi_control, is_dangerous_extension, parse_buhphone_message_xml,
    sanitize_buhphone_preview, ActiveSessionResponse, AgentShortRef, AuthorizationQrCodeResponse,
    BuhphoneMessageXml, ChatKind, ChatMessage, ChatSummary, ConferenceMemberResponse,
    DeleteActiveSessionRequest, DepartmentRef, ForwardSource, MessageForward, MessageReaction,
    MessageReply, QueryDirection, SendMessageOptions, SessionState, SupportLineSummary,
    UploadedFile,
};
pub use service::{
    expected_ticket_file_path, extract_legacy_forward_body, format_legacy_forward_text,
    strip_legacy_forward_comment, ConnectService, MAX_UPLOAD_FILE_BYTES,
};
pub use storage::LocalStore;
pub use tickets::{
    format_duration_hhmm, format_ticket_history_event_ru, parse_duration_hhmm,
    parse_ticket_error_body, priority_label_ru, status_is_closed, subscription_label_ru,
    translate_ticket_error_code_ru, AgentShortResponse, CounterpartShortResponse,
    CreateTicketRequest, CreateTicketResponse, EditTicketRequest, EditTicketResponse,
    LineClientCandidate, TicketAdditionalFieldDef, TicketAdditionalFieldValue, TicketChannel,
    TicketDataResponse, TicketDetail, TicketErrorDataResponse, TicketFile, TicketFileResponse,
    TicketFullResponse, TicketHistoryItem, TicketHistoryItemResponse, TicketKind,
    TicketListFilter, TicketResponse, TicketStatus, TicketSummary, TicketSystemData, TicketType,
    TicketsSort, UploadTicketFileResponse,
};
pub use xmpp::{RealtimeEvent, SessionCloseReason, XmppCommand, XmppConfig, XmppTimings};

#[cfg(test)]
mod tests;
