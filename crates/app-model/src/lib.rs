pub mod commands;
pub mod demo;
pub mod events;
pub mod format;
pub mod media;
pub mod presence;
pub mod state;
pub mod system_msg;
pub mod worker;

pub use commands::AppCommand;
pub use events::AppEvent;
pub use media::{render_qr_rgba, MediaManager, RgbaFrame};
pub use presence::{PresenceKind, PresenceTracker};
pub use connect_core::{
    is_birthday_within_days, normalize_birthday_opt, normalize_clients_period_days,
    HostCheckStatus, DEFAULT_CLIENTS_PERIOD_DAYS,
};
pub use state::{
    build_active_sessions_vm, clean_device_name, compute_unread_counters, expected_audio_path,
    expected_download_path_in, format_device_subtitle, has_allowed_audio_extension,
    is_attachment_downloaded_in, is_dangerous_extension, is_safe_audio_message,
    parse_iso_timestamp_utc, sanitize_file_name, sanitize_path_component, should_auto_download,
    should_auto_download_ticket_file, ticket_is_unread_for_home, ticket_kinds_for_line,
    ticket_matches_home, ticket_types_for_kind, ActiveSessionItem, AutoDownloadSettings,
    ChatFilterTab, ChatListItem, ClientLineVm, ComposerMode, ConnectionState, HomeTicketsFilter,
    HostCheckItem, MessageItem, OwnProfile, ReactionSummary, TicketCardVm,
    TicketCreateDefaultsVm, TicketCreateDraft, TicketDetailVm, TicketEditDraft, TicketFileVm,
    TicketFilterQuery, TicketMessageVm, TicketOptionVm, TicketStatusPreset, TicketSummaryVm,
    TicketSystemOptionsVm, UnreadCounters,
};
pub use system_msg::{
    format_system_message, is_bot_msg_type, is_plain_text_or_file, is_system_pill_type,
    is_ticket_msg_type, needs_raw_xml_enrichment, EntityNames, FormattedSystemMessage,
    TicketEventKind, TicketMessageRef,
};
pub use worker::{AppConfig, AppController};
