use std::path::PathBuf;

use crate::media::RgbaFrame;
use crate::presence::PresenceKind;
use crate::state::{
    ActiveSessionItem, ChatListItem, ClientLineVm, ComposerMode, ConnectionState, HostCheckItem,
    MessageItem, OwnProfile, TicketCreateDefaultsVm, TicketDetailVm, TicketOptionVm,
    TicketSummaryVm, TicketSystemOptionsVm, UnreadCounters,
};

#[derive(Debug, Clone)]
pub enum AppEvent {
    SessionReady {
        user_name: String,
        login: String,
        agent_id: String,
        server_url: String,
        own_presence: PresenceKind,
        access_tickets: bool,
        profile: OwnProfile,
        xmpp_connected: bool,
    },
    RequireLogin {
        server_url: String,
        message: Option<String>,
        original_login: Option<String>,
        original_running: bool,
    },
    LoginBusy(bool),
    LoginFailed {
        message: String,
    },
    ConnectionChanged(ConnectionState),
    OwnPresenceChanged(PresenceKind),
    HostDiagnosticsUpdated {
        checking: bool,
        items: Vec<HostCheckItem>,
        log_text: String,
    },
    ActiveSessionsUpdated {
        loading: bool,
        current: Option<ActiveSessionItem>,
        others: Vec<ActiveSessionItem>,
        error: Option<String>,
        from_cache: bool,
    },
    LoginQrUpdated {
        loading: bool,
        payload: Option<String>,
        expired_at_ms: Option<i64>,
        error: Option<String>,
    },
    ChatsReplaced {
        chats: Vec<ChatListItem>,
        total_unread: i32,
    },
    ClientLinesUpdated {
        lines: Vec<ClientLineVm>,
        selected_line_name: String,
        has_provided_lines: bool,
    },
    ChatUpdated {
        chat: ChatListItem,
        total_unread: i32,
    },
    ActiveChatHeader {
        chat_key: String,
        title: String,
        subtitle: String,
        avatar_url: Option<String>,
        avatar_letter: String,
        avatar_color_idx: i32,
        is_group: bool,
        notifications_enabled: bool,
        presence: PresenceKind,
        typing_text: String,
    },
    MessagesReplaced {
        chat_key: String,
        items: Vec<MessageItem>,
        has_more: bool,
    },
    MessagesPrepended {
        chat_key: String,
        items: Vec<MessageItem>,
        added_count: usize,
        has_more: bool,
    },
    MessageUpserted {
        chat_key: String,
        item: Box<MessageItem>,
    },
    MessageRemoved {
        chat_key: String,
        message_id: String,
    },
    PinnedMessagesUpdated {
        chat_key: String,
        message_id: String,
        preview: String,
        count: usize,
    },
    NavigateToChat {
        section: i32,
        chat_key: String,
        message_id: Option<String>,
    },
    ComposerModeChanged(ComposerMode),
    TypingChanged {
        chat_key: String,
        typing_text: String,
    },
    PresenceChanged {
        chat_key: String,
        presence: PresenceKind,
        is_mobile: bool,
        subtitle: String,
    },
    AvatarReady {
        url: String,
        frame: RgbaFrame,
    },
    OwnAvatarReady {
        url: String,
        frame: RgbaFrame,
    },
    PreviewReady {
        message_id: String,
        frame: RgbaFrame,
    },
    FullImageReady {
        message_id: String,
        file_name: String,
        frame: RgbaFrame,
    },
    TransferProgress {
        chat_key: String,
        message_id: String,
        percent: i32, // -1 done/hidden, 0..=100 progress
        label: String,
    },
    FileDownloadedState {
        chat_key: String,
        message_id: String,
        downloaded: bool,
    },
    UploadProgress {
        percent: i32, // -1 hidden
        label: String,
    },
    AudioStateChanged {
        message_id: String,
        playing: bool,
        paused: bool,
    },
    IncomingNotification {
        title: String,
        body: String,
        chat_key: String,
    },
    UnreadTotalChanged(i32),
    UnreadCountersChanged(UnreadCounters),
    ErrorToast(String),
    InfoToast(String),
    TicketsUpdated(Vec<TicketSummaryVm>),
    HomeTicketsUpdated(Vec<TicketSummaryVm>),
    TicketSystemDataUpdated(TicketSystemOptionsVm),
    TicketExecutorsUpdated(Vec<TicketOptionVm>),
    TicketEditSaved {
        ticket_id: String,
        close_after: bool,
    },
    TicketDetailUpdated(Box<TicketDetailVm>),
    TicketCreateFormOpened(Box<TicketCreateDefaultsVm>),
    TicketCreateKindsUpdated(Vec<TicketOptionVm>),
    TicketCreateTypesUpdated(Vec<TicketOptionVm>),
    TicketCreateClientsUpdated(Vec<TicketOptionVm>),
    TicketCreated {
        ticket_id: String,
        number: String,
    },
    TicketCreateFailed(String),
    TicketFileUploadProgress {
        ticket_id: String,
        percent: i32, // -1 hidden/done, 0..=100 progress
        label: String,
    },
    TicketFileDeleted {
        ticket_id: String,
        file_id: String,
    },
    FileReadyToOpen(PathBuf),
    FileReadyToReveal(PathBuf),
}
