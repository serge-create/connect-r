use std::path::PathBuf;

use crate::presence::PresenceKind;
use crate::state::{
    AutoDownloadSettings, ChatFilterTab, HomeTicketsFilter, TicketCreateDraft, TicketEditDraft,
    TicketFilterQuery,
};

#[derive(Debug, Clone)]
pub enum AppCommand {
    Init,
    Login {
        server_url: String,
        login: String,
        password: String,
        remember_me: bool,
    },
    LoginFromOriginalConnect {
        server_url: String,
    },
    Logout,
    RefreshChats,
    SelectChat {
        chat_key: String,
    },
    LoadOlderMessages {
        chat_key: String,
    },
    SetSearchQuery(String),
    SetChatSearchQuery(String),
    SetFilterTab(ChatFilterTab),
    SetActiveSection(i32),
    SelectClientLine {
        line_id: String,
    },
    SendMessage {
        text: String,
    },
    StartReply {
        message_id: String,
    },
    JumpToMessage {
        message_id: String,
    },
    OpenReplySource {
        source_message_id: String,
    },
    OpenForwardSource {
        source_message_id: String,
    },
    StartEdit {
        message_id: String,
    },
    StartForward {
        message_id: String,
    },
    ForwardMessageTo {
        target_chat_key: String,
        comment: String,
    },
    ForwardMessagesTo {
        message_ids: Vec<String>,
        target_chat_keys: Vec<String>,
        comment: String,
    },
    CancelComposerMode,
    DeleteMessage {
        message_id: String,
    },
    TogglePin {
        message_id: String,
    },
    ToggleReaction {
        message_id: String,
        emoji: String,
    },
    MarkAsRead {
        chat_key: String,
        message_id: String,
    },
    SendFile {
        path: PathBuf,
        comment: Option<String>,
    },
    SendImageBytes {
        filename: String,
        bytes: Vec<u8>,
    },
    DownloadAttachment {
        message_id: String,
    },
    CancelDownload {
        message_id: String,
    },
    OpenAttachment {
        message_id: String,
    },
    ShowAttachmentInFolder {
        message_id: String,
    },
    SaveAttachmentAs {
        message_id: String,
        dest: PathBuf,
    },
    RequestAvatar {
        url: String,
    },
    RequestPreview {
        message_id: String,
    },
    RequestFullImage {
        message_id: String,
    },
    PlayPauseAudio {
        message_id: String,
    },
    StopAudio,
    SetOwnPresence {
        presence: PresenceKind,
    },
    SetAutoAway {
        away: bool,
    },
    SetWindowFocused(bool),
    SetConferenceNotifications {
        chat_id: String,
        enabled: bool,
    },
    SetClientsPeriodDays(u32),
    RunHostDiagnostics,
    RunHostDiagnosticsForLogin {
        login: Option<String>,
    },
    LoadActiveSessions,
    TerminateSession {
        token: String,
    },
    TerminateAllOtherSessions,
    RequestLoginQr,
    UpdateAutoDownloadSettings(AutoDownloadSettings),
    LoadTickets {
        search: String,
        only_open: bool,
    },
    LoadTicketsFiltered(TicketFilterQuery),
    LoadHomeTickets {
        filter: HomeTicketsFilter,
    },
    SelectTicket {
        ticket_id: String,
    },
    FetchTicketExecutors {
        line_id: Option<String>,
    },
    SaveTicketEdit {
        ticket_id: String,
        draft: TicketEditDraft,
        close_after: bool,
    },
    SetTicketShadowing {
        ticket_id: String,
        is_subscribed: bool,
        subscription_type: String,
    },
    SendTicketMessage {
        ticket_id: String,
        text: String,
    },
    EditTicketMessage {
        ticket_id: String,
        message_id: String,
        new_text: String,
    },
    DeleteTicketMessage {
        ticket_id: String,
        message_id: String,
    },
    DownloadTicketFile {
        ticket_id: String,
        file_id: String,
        file_name: String,
    },
    OpenCreateTicketForm {
        line_id: Option<String>,
        initiator_id: Option<String>,
        initiator_name: Option<String>,
        description: Option<String>,
    },
    OpenCreateTicketFromMessage {
        message_id: Option<String>,
    },
    SelectCreateTicketLine {
        line_id: String,
    },
    SelectCreateTicketKind {
        kind_id: String,
    },
    SearchTicketClients {
        line_id: String,
        query: String,
    },
    CreateTicket {
        draft: TicketCreateDraft,
    },
    UploadTicketFile {
        ticket_id: String,
        path: PathBuf,
    },
    DeleteTicketFile {
        ticket_id: String,
        file_id: String,
    },
    OpenTicketClientChat {
        ticket_id: String,
    },
    Shutdown,
    InjectDemoIncoming {
        chat_key: String,
        text: String,
    },
}
