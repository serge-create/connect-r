mod audio;
mod auth;
mod chats;
mod media;
mod messages;
mod realtime;
mod settings_ops;
mod tickets;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use connect_core::{
    ChatMessage, ChatSummary, ConnectError, ConnectService, KeyringSecretStore, MemorySecretStore,
    RealtimeEvent, SecretStore, SupportLineSummary, TicketDetail, TicketSummary, TicketSystemData,
    DEFAULT_ROUTER_URL,
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::warn;
use crate::commands::AppCommand;
use crate::demo::{start_demo_server, DemoServer};
use crate::events::AppEvent;
use crate::media::{MediaManager, DEFAULT_MEDIA_CACHE_MAX_BYTES};
use crate::presence::{PresenceKind, PresenceTracker};
use crate::state::{
    ActiveSessionItem, AutoDownloadSettings, ChatFilterTab, ComposerMode, ConnectionState,
    HomeTicketsFilter, OwnProfile, TicketCardVm, TicketFilterQuery, TicketStatusPreset,
};
use crate::system_msg::EntityNames;

use audio::AudioController;

pub const HISTORY_PAGE_SIZE: u32 = 50;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub db_path: PathBuf,
    pub media_dir: PathBuf,
    pub media_cache_max_bytes: usize,
    pub demo_mode: bool,
    pub use_memory_secret_store: bool,
    pub initial_server_url: String,
    pub env_email: Option<String>,
    pub env_password: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let db_path = connect_core::default_db_path();
        let media_dir = std::env::var("CONNECT_MEDIA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| connect_core::default_data_dir().join("media"));
        let initial_server_url = std::env::var("CONNECT_BASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ROUTER_URL.to_string());
        Self {
            db_path,
            media_dir,
            media_cache_max_bytes: DEFAULT_MEDIA_CACHE_MAX_BYTES,
            demo_mode: false,
            use_memory_secret_store: false,
            initial_server_url,
            env_email: std::env::var("CONNECT_EMAIL").ok().filter(|s| !s.trim().is_empty()),
            env_password: std::env::var("CONNECT_PASSWORD").ok().filter(|s| !s.is_empty()),
        }
    }
}

pub type EventSink = Arc<dyn Fn(AppEvent) + Send + Sync + 'static>;

/// UI-agnostic controller owning the background Tokio runtime, `ConnectService`,
/// media LRU cache, presence tracker, and realtime event loop.
pub struct AppController {
    rt: tokio::runtime::Runtime,
    cmd_tx: UnboundedSender<AppCommand>,
    #[allow(dead_code)]
    service: ConnectService,
    #[allow(dead_code)]
    demo_server: Option<DemoServer>,
}

impl AppController {
    pub fn start(config: AppConfig, sink: EventSink) -> Result<Self, ConnectError> {
        let secret_store: Arc<dyn SecretStore> =
            if config.demo_mode || config.use_memory_secret_store {
                Arc::new(MemorySecretStore::new())
            } else {
                Arc::new(KeyringSecretStore::new())
            };
        Self::start_with_secret_store(config, secret_store, sink)
    }

    pub fn start_with_secret_store(
        config: AppConfig,
        secret_store: Arc<dyn SecretStore>,
        sink: EventSink,
    ) -> Result<Self, ConnectError> {
        if let Some(parent) = config.db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let service = ConnectService::open_with_secret_store(&config.db_path, secret_store)?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("app-model-rt")
            .build()
            .map_err(|e| ConnectError::Storage(format!("tokio runtime: {e}")))?;

        let demo_server = if config.demo_mode {
            Some(
                rt.block_on(start_demo_server())
                    .map_err(|e| ConnectError::Network(format!("demo server: {e}")))?,
            )
        } else {
            None
        };

        let demo_base_url = demo_server.as_ref().map(|d| d.base_url.clone());
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (rt_ev_tx, rt_ev_rx) = mpsc::unbounded_channel();
        let media = MediaManager::new(config.media_dir.clone(), config.media_cache_max_bytes);
        let svc_worker = service.clone();

        rt.spawn(async move {
            let mut worker = WorkerState::new(
                config,
                svc_worker,
                media,
                sink,
                rt_ev_tx,
                demo_base_url,
            );
            worker.run(cmd_rx, rt_ev_rx).await;
        });

        Ok(Self {
            rt,
            cmd_tx,
            service,
            demo_server,
        })
    }

    pub fn send(&self, cmd: AppCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(AppCommand::Shutdown);
        self.service.stop_realtime();
    }

    pub fn runtime_handle(&self) -> &tokio::runtime::Handle {
        self.rt.handle()
    }

    pub fn set_original_settings_override(
        &self,
        shared_settings: PathBuf,
        process_lock: Option<PathBuf>,
    ) {
        self.service
            .set_original_settings_override(shared_settings, process_lock);
    }
}


struct WorkerState {
    config: AppConfig,
    service: ConnectService,
    media: MediaManager,
    sink: EventSink,
    rt_ev_tx: UnboundedSender<RealtimeEvent>,
    demo_base_url: Option<String>,

    own_agent_id: String,
    own_session_id: String,
    own_user_name: String,
    own_login: String,
    own_profile: OwnProfile,
    own_presence: PresenceKind,
    auto_away_active: bool,
    window_focused: bool,
    connection: ConnectionState,
    access_tickets: bool,
    auto_download_settings: AutoDownloadSettings,
    active_sessions_current: Option<ActiveSessionItem>,
    active_sessions_others: Vec<ActiveSessionItem>,
    last_own_presence_sessions_refresh: Option<Instant>,

    all_chats: Vec<ChatSummary>,
    filter_tab: ChatFilterTab,
    active_section: i32,
    selected_client_line_id: Option<String>,
    support_lines: Vec<SupportLineSummary>,
    search_query: String,
    chat_search_query: String,

    active_chat_key: Option<String>,
    active_messages: Vec<ChatMessage>,
    active_pinned_messages: Vec<ChatMessage>,
    has_more_history: HashMap<String, bool>,
    loading_history: bool,
    composer_mode: ComposerMode,

    presence: PresenceTracker,
    typing_until: HashMap<String, (String, Instant)>,

    tickets: Vec<TicketSummary>,
    home_tickets: Vec<TicketSummary>,
    home_tickets_filter: HomeTicketsFilter,
    home_tickets_loaded: bool,
    ticket_system_data: TicketSystemData,
    active_ticket_id: Option<String>,
    audio: AudioController,
    active_downloads: Arc<Mutex<HashMap<String, tokio::task::AbortHandle>>>,

    entity_names: EntityNames,
    active_ticket_cards: HashMap<String, TicketCardVm>,
    ticket_details_cache: HashMap<String, TicketDetail>,
    fetched_ticket_ids: HashSet<String>,
}


impl WorkerState {
    fn new(
        config: AppConfig,
        service: ConnectService,
        media: MediaManager,
        sink: EventSink,
        rt_ev_tx: UnboundedSender<RealtimeEvent>,
        demo_base_url: Option<String>,
    ) -> Self {
        Self {
            config,
            service,
            media,
            sink: sink.clone(),
            rt_ev_tx,
            demo_base_url,
            own_agent_id: String::new(),
            own_session_id: String::new(),
            own_user_name: String::new(),
            own_login: String::new(),
            own_profile: OwnProfile::default(),
            own_presence: PresenceKind::Online,
            auto_away_active: false,
            window_focused: true,
            connection: ConnectionState::Disconnected,
            access_tickets: false,
            auto_download_settings: AutoDownloadSettings::default(),
            active_sessions_current: None,
            active_sessions_others: Vec::new(),
            last_own_presence_sessions_refresh: None,
            all_chats: Vec::new(),
            filter_tab: ChatFilterTab::All,
            active_section: 4,
            selected_client_line_id: None,
            support_lines: Vec::new(),
            search_query: String::new(),
            chat_search_query: String::new(),
            active_chat_key: None,
            active_messages: Vec::new(),
            active_pinned_messages: Vec::new(),
            has_more_history: HashMap::new(),
            loading_history: false,
            composer_mode: ComposerMode::Normal,
            presence: PresenceTracker::default(),
            typing_until: HashMap::new(),
            tickets: Vec::new(),
            home_tickets: Vec::new(),
            home_tickets_filter: HomeTicketsFilter::All,
            home_tickets_loaded: false,
            ticket_system_data: TicketSystemData::default(),
            active_ticket_id: None,
            audio: AudioController::new(sink.clone()),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            entity_names: EntityNames::default(),
            active_ticket_cards: HashMap::new(),
            ticket_details_cache: HashMap::new(),
            fetched_ticket_ids: HashSet::new(),
        }
    }

    async fn run(
        &mut self,
        mut cmd_rx: UnboundedReceiver<AppCommand>,
        mut rt_ev_rx: UnboundedReceiver<RealtimeEvent>,
    ) {
        let mut typing_tick = tokio::time::interval(Duration::from_secs(2));
        typing_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                Some(cmd) = cmd_rx.recv() => {
                    if matches!(cmd, AppCommand::Shutdown) {
                        self.audio.stop();
                        self.service.stop_realtime();
                        break;
                    }
                    self.handle_command(cmd).await;
                }
                Some(ev) = rt_ev_rx.recv() => {
                    self.handle_realtime_event(ev).await;
                }
                _ = typing_tick.tick() => {
                    self.prune_expired_typing();
                }
                else => break,
            }
        }
    }

    async fn handle_command(&mut self, cmd: AppCommand) {
        match cmd {
            AppCommand::Init => self.cmd_init().await,
            AppCommand::Login {
                server_url,
                login,
                password,
                remember_me,
            } => self.cmd_login(server_url, login, password, remember_me).await,
            AppCommand::LoginFromOriginalConnect { server_url } => {
                self.cmd_login_from_original(server_url).await
            }
            AppCommand::Logout => self.cmd_logout().await,
            AppCommand::RefreshChats => self.cmd_refresh_chats().await,
            AppCommand::SelectChat { chat_key } => self.cmd_select_chat(chat_key).await,
            AppCommand::LoadOlderMessages { chat_key } => self.cmd_load_older(chat_key).await,
            AppCommand::SetSearchQuery(q) => {
                self.search_query = q;
                self.emit_filtered_chats();
            }
            AppCommand::SetChatSearchQuery(q) => {
                self.chat_search_query = q;
                self.emit_active_feed(true);
            }
            AppCommand::SetFilterTab(tab) => {
                self.filter_tab = tab;
                self.emit_filtered_chats();
            }
            AppCommand::SetActiveSection(section) => {
                self.active_section = section;
                if section == 2 {
                    self.emit_client_lines();
                }
                if matches!(section, 1 | 2 | 4) {
                    self.emit_filtered_chats();
                }
            }
            AppCommand::SelectClientLine { line_id } => {
                if !line_id.is_empty() {
                    self.selected_client_line_id = Some(line_id);
                }
                self.emit_client_lines();
                if self.active_section == 2 {
                    self.emit_filtered_chats();
                }
            }
            AppCommand::SendMessage { text } => self.cmd_send_message(text).await,
            AppCommand::StartReply { message_id } => self.cmd_start_reply(message_id),
            AppCommand::JumpToMessage { message_id } => self.cmd_jump_to_message(message_id).await,
            AppCommand::OpenReplySource { source_message_id } => {
                self.cmd_open_reply_source(source_message_id).await
            }
            AppCommand::OpenForwardSource { source_message_id } => {
                self.cmd_open_forward_source(source_message_id).await
            }
            AppCommand::StartEdit { message_id } => self.cmd_start_edit(message_id),
            AppCommand::StartForward { message_id } => self.cmd_start_forward(message_id),
            AppCommand::ForwardMessageTo {
                target_chat_key,
                comment,
            } => self.cmd_forward_to(target_chat_key, comment).await,
            AppCommand::ForwardMessagesTo {
                message_ids,
                target_chat_keys,
                comment,
            } => {
                self.cmd_forward_messages_to(message_ids, target_chat_keys, comment)
                    .await
            }
            AppCommand::CancelComposerMode => {
                self.composer_mode = ComposerMode::Normal;
                (self.sink)(AppEvent::ComposerModeChanged(ComposerMode::Normal));
            }
            AppCommand::DeleteMessage { message_id } => self.cmd_delete_message(message_id).await,
            AppCommand::TogglePin { message_id } => self.cmd_toggle_pin(message_id).await,
            AppCommand::ToggleReaction { message_id, emoji } => {
                self.cmd_toggle_reaction(message_id, emoji).await
            }
            AppCommand::MarkAsRead {
                chat_key,
                message_id,
            } => self.cmd_mark_as_read(chat_key, message_id).await,
            AppCommand::SendFile { path, comment } => self.cmd_send_file(path, comment).await,
            AppCommand::SendImageBytes { filename, bytes } => {
                self.cmd_send_image_bytes(filename, bytes).await
            }
            AppCommand::DownloadAttachment { message_id } => {
                self.cmd_download_attachment(message_id, false, false, None)
                    .await
            }
            AppCommand::CancelDownload { message_id } => {
                self.cmd_cancel_download(message_id);
            }
            AppCommand::OpenAttachment { message_id } => {
                self.cmd_download_attachment(message_id, false, true, None)
                    .await
            }
            AppCommand::ShowAttachmentInFolder { message_id } => {
                self.cmd_download_attachment(message_id, true, false, None)
                    .await
            }
            AppCommand::SaveAttachmentAs { message_id, dest } => {
                self.cmd_download_attachment(message_id, false, false, Some(dest))
                    .await
            }
            AppCommand::RequestAvatar { url } => self.cmd_request_avatar(url),
            AppCommand::RequestPreview { message_id } => self.cmd_request_preview(message_id),
            AppCommand::RequestFullImage { message_id } => self.cmd_request_full_image(message_id),
            AppCommand::PlayPauseAudio { message_id } => self.cmd_play_pause_audio(message_id).await,
            AppCommand::StopAudio => self.audio.stop(),
            AppCommand::SetOwnPresence { presence } => {
                self.auto_away_active = false;
                self.own_presence = presence;
                if let Err(e) = self
                    .service
                    .set_own_presence_with_auto(presence.as_i32(), false)
                {
                    warn!(error = %e, "set_own_presence failed");
                }
                (self.sink)(AppEvent::OwnPresenceChanged(presence));
            }
            AppCommand::SetAutoAway { away } => {
                let (next_presence, next_auto_flag, changed) =
                    compute_auto_away_transition(self.own_presence, self.auto_away_active, away);
                self.auto_away_active = next_auto_flag;
                if changed {
                    self.own_presence = next_presence;
                    if let Err(e) = self
                        .service
                        .set_own_presence_with_auto(next_presence.as_i32(), true)
                    {
                        warn!(error = %e, "auto-away set_own_presence failed");
                    }
                    (self.sink)(AppEvent::OwnPresenceChanged(next_presence));
                }
            }
            AppCommand::SetWindowFocused(focused) => {
                self.window_focused = focused;
            }
            AppCommand::SetConferenceNotifications { chat_id, enabled } => {
                self.cmd_set_conference_notifications(chat_id, enabled)
                    .await;
            }
            AppCommand::SetClientsPeriodDays(days) => {
                self.cmd_set_clients_period_days(days).await;
            }
            AppCommand::RunHostDiagnostics => self.cmd_run_host_diagnostics_for_login(None),
            AppCommand::RunHostDiagnosticsForLogin { login } => {
                self.cmd_run_host_diagnostics_for_login(login);
            }
            AppCommand::LoadActiveSessions => self.cmd_load_active_sessions().await,
            AppCommand::TerminateSession { token } => self.cmd_terminate_session(token).await,
            AppCommand::TerminateAllOtherSessions => self.cmd_terminate_all_other_sessions().await,
            AppCommand::RequestLoginQr => self.cmd_request_login_qr().await,
            AppCommand::UpdateAutoDownloadSettings(settings) => {
                self.auto_download_settings = settings;
            }
            AppCommand::LoadTickets { search, only_open } => {
                let query = TicketFilterQuery {
                    search,
                    status_preset: if only_open {
                        TicketStatusPreset::Open
                    } else {
                        TicketStatusPreset::All
                    },
                    ..Default::default()
                };
                self.cmd_load_tickets(query).await
            }
            AppCommand::LoadTicketsFiltered(query) => self.cmd_load_tickets(query).await,
            AppCommand::LoadHomeTickets { filter } => self.cmd_load_home_tickets(filter).await,
            AppCommand::SelectTicket { ticket_id } => self.cmd_select_ticket(ticket_id).await,
            AppCommand::FetchTicketExecutors { line_id } => {
                self.cmd_fetch_ticket_executors(line_id).await
            }
            AppCommand::SaveTicketEdit {
                ticket_id,
                draft,
                close_after,
            } => self.cmd_save_ticket_edit(ticket_id, draft, close_after).await,
            AppCommand::SetTicketShadowing {
                ticket_id,
                is_subscribed,
                subscription_type,
            } => {
                self.cmd_set_ticket_shadowing(ticket_id, is_subscribed, subscription_type)
                    .await
            }
            AppCommand::SendTicketMessage { ticket_id, text } => {
                self.cmd_send_ticket_message(ticket_id, text).await
            }
            AppCommand::EditTicketMessage {
                ticket_id,
                message_id,
                new_text,
            } => {
                self.cmd_edit_ticket_message(ticket_id, message_id, new_text)
                    .await
            }
            AppCommand::DeleteTicketMessage {
                ticket_id,
                message_id,
            } => {
                self.cmd_delete_ticket_message(ticket_id, message_id).await
            }
            AppCommand::DownloadTicketFile {
                ticket_id,
                file_id,
                file_name,
            } => {
                self.cmd_download_ticket_file(ticket_id, file_id, file_name)
                    .await
            }
            AppCommand::OpenCreateTicketForm {
                line_id,
                initiator_id,
                initiator_name,
                description,
            } => {
                self.cmd_open_create_ticket_form(line_id, initiator_id, initiator_name, description)
                    .await
            }
            AppCommand::OpenCreateTicketFromMessage { message_id } => {
                self.cmd_open_create_ticket_from_message(message_id).await
            }
            AppCommand::SelectCreateTicketLine { line_id } => {
                self.cmd_select_create_ticket_line(line_id).await
            }
            AppCommand::SelectCreateTicketKind { kind_id } => {
                self.cmd_select_create_ticket_kind(kind_id)
            }
            AppCommand::SearchTicketClients { line_id, query } => {
                self.cmd_search_ticket_clients(line_id, query).await
            }
            AppCommand::CreateTicket { draft } => self.cmd_create_ticket(draft).await,
            AppCommand::UploadTicketFile { ticket_id, path } => {
                self.cmd_upload_ticket_file(ticket_id, path).await
            }
            AppCommand::DeleteTicketFile { ticket_id, file_id } => {
                self.cmd_delete_ticket_file(ticket_id, file_id).await
            }
            AppCommand::OpenTicketClientChat { ticket_id } => {
                self.cmd_open_ticket_client_chat(ticket_id).await
            }
            AppCommand::InjectDemoIncoming { chat_key, text } => {
                self.cmd_inject_demo_incoming(chat_key, text);
            }
            AppCommand::Shutdown => {}
        }
    }

    pub(super) fn resolved_downloads_dir(&self) -> PathBuf {
        self.auto_download_settings
            .downloads_dir
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| self.config.media_dir.join("downloads"))
    }

    pub(super) fn resolved_ticket_downloads_dir(&self) -> PathBuf {
        self.auto_download_settings
            .downloads_dir
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| self.config.media_dir.join("ticket_files"))
    }
}

/// Pure Auto-Away presence transition state machine matching original
/// `IdleSystemService`:
/// - `away = true`: transitions `Online -> Away` ONLY when currently `Online`
///   and `!auto_away_active`; NEVER overrides manual `Away`, `Dnd`, or `Offline`.
/// - `away = false`: if `auto_away_active`, restores `Away -> Online` ONLY if
///   still `Away` (never clobbers manual `Dnd`/`Offline`), and always clears
///   `auto_away_active`.
pub(crate) fn compute_auto_away_transition(
    current: PresenceKind,
    auto_away_active: bool,
    away: bool,
) -> (PresenceKind, bool, bool) {
    if away {
        if matches!(current, PresenceKind::Online) && !auto_away_active {
            (PresenceKind::Away, true, true)
        } else {
            (current, auto_away_active, false)
        }
    } else if auto_away_active {
        if matches!(current, PresenceKind::Away) {
            (PresenceKind::Online, false, true)
        } else {
            (current, false, false)
        }
    } else {
        (current, false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::compute_auto_away_transition;
    use crate::presence::PresenceKind;

    #[test]
    fn auto_away_state_machine_preserves_manual_statuses() {
        // Online -> auto-away -> back to Online
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Online, false, true),
            (PresenceKind::Away, true, true)
        );
        // Repeated idle tick is a no-op
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Away, true, true),
            (PresenceKind::Away, true, false)
        );
        // Return from idle restores Online
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Away, true, false),
            (PresenceKind::Online, false, true)
        );
        // Manual DND is NEVER overridden by idle or return
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Dnd, false, true),
            (PresenceKind::Dnd, false, false)
        );
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Dnd, true, false),
            (PresenceKind::Dnd, false, false)
        );
        // Manual Away is NEVER auto-restored to Online
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Away, false, true),
            (PresenceKind::Away, false, false)
        );
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Away, false, false),
            (PresenceKind::Away, false, false)
        );
        // Offline is NEVER overridden
        assert_eq!(
            compute_auto_away_transition(PresenceKind::Offline, false, true),
            (PresenceKind::Offline, false, false)
        );
    }
}
