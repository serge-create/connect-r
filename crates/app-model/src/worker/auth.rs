use std::collections::HashMap;
use connect_core::{ChatKind, ChatMessage, ConnectError};
use tracing::{info, warn};
use crate::events::AppEvent;
use crate::state::{
    build_ticket_card_vm, ComposerMode, ConnectionState, OwnProfile, TicketCardVm,
    TicketFilterQuery,
};
use crate::system_msg::{format_system_message, needs_raw_xml_enrichment, EntityNames};

use super::WorkerState;

impl WorkerState {
    pub(super) async fn cmd_init(&mut self) {
        if let Some(demo_url) = self.demo_base_url.clone() {
            // Fast path: display cached chats immediately, then refresh session token/URL
            // against the fresh ephemeral port of the in-process demo server.
            let has_cached = self
                .service
                .load_saved_session()
                .ok()
                .flatten()
                .is_some();
            if has_cached {
                self.load_and_emit_ticket_system_data();
                self.load_cached_and_emit(true).await;
            }
            self.cmd_login(
                demo_url,
                "demo@1c-connect.local".to_string(),
                "demo-pass".to_string(),
                true,
            )
            .await;
            self.seed_demo_presence();
            if self.active_chat_key.is_none() {
                if let Some(first_key) = self
                    .all_chats
                    .iter()
                    .find(|c| c.kind == ChatKind::Conference)
                    .or_else(|| self.all_chats.first())
                    .map(|c| c.chat_key.clone())
                {
                    self.cmd_select_chat(first_key).await;
                }
            }
            return;
        }

        match self.service.load_saved_session() {
            Ok(Some(session)) if !session.token.is_empty() => {
                let needs_profile_backfill = session.user_email.trim().is_empty()
                    && session.user_post.trim().is_empty()
                    && session.user_department.trim().is_empty()
                    && session.user_surname.trim().is_empty();
                self.apply_and_emit_session_ready(&session);
                self.load_and_emit_ticket_system_data();
                self.load_cached_and_emit(false).await;
                if needs_profile_backfill {
                    match self.service.refresh_session_metadata().await {
                        Ok(refreshed) => {
                            self.apply_and_emit_session_ready(&refreshed);
                        }
                        Err(err) => {
                            warn!(
                                error = %err,
                                "Startup profile backfill skipped; keeping cached session"
                            );
                        }
                    }
                }
                self.start_realtime_or_polling();
                self.cmd_refresh_chats().await;
            }
            _ => {
                if let (Some(email), Some(password)) =
                    (self.config.env_email.clone(), self.config.env_password.clone())
                {
                    info!("Auto-login using CONNECT_EMAIL / CONNECT_PASSWORD env vars");
                    self.cmd_login(
                        self.config.initial_server_url.clone(),
                        email,
                        password,
                        true,
                    )
                    .await;
                } else {
                    self.emit_require_login(None).await;
                }
            }
        }
    }

    fn seed_demo_presence(&mut self) {
        self.presence.update("u-petrova", "mobile-android", 1, false);
        self.presence.update("u-sidorov", "desktop-win", 1, false);
        self.presence.update("u-smirnov", "iphone-ios", 4, false);
        self.presence.update("u-kozlova", "android-app", 1, false);
        self.presence.update("u-morozov", "desktop-win", 1, false);
        self.emit_filtered_chats();
    }

    fn apply_and_emit_session_ready(&mut self, session: &connect_core::SessionState) {
        self.own_agent_id = session.agent_id.clone();
        self.own_session_id = session.session_id.clone();
        self.own_user_name = session.user_display_name.clone();
        self.own_login = session.login.clone();
        self.own_profile = OwnProfile::from_session(session);
        self.access_tickets = session.access_to_service_desk || self.demo_base_url.is_some();
        (self.sink)(AppEvent::SessionReady {
            user_name: self.own_user_name.clone(),
            login: self.own_login.clone(),
            agent_id: self.own_agent_id.clone(),
            server_url: session.router_url.clone(),
            own_presence: self.own_presence,
            access_tickets: self.access_tickets,
            profile: self.own_profile.clone(),
            xmpp_connected: self.connection.is_xmpp_connected(),
        });
        if let Some(url) = self
            .own_profile
            .avatar_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.cmd_request_own_avatar(url.to_string());
        }
    }

    async fn load_cached_and_emit(&mut self, emit_session: bool) {
        if emit_session {
            if let Ok(Some(session)) = self.service.load_saved_session() {
                self.apply_and_emit_session_ready(&session);
            }
        }
        if let Ok(chats) = self.service.load_cached_chats() {
            self.all_chats = chats;
            self.seed_entity_names_from_core();
            self.enrich_chat_summaries();
            self.emit_client_lines();
            self.emit_filtered_chats();
        }
        if let Ok(cached_tickets) = self.service.load_cached_tickets() {
            if !cached_tickets.is_empty() {
                self.tickets = cached_tickets;
                self.seed_company_names_from_tickets();
                self.emit_tickets(&TicketFilterQuery::default());
            }
        }
    }

    pub(super) fn seed_company_names_from_tickets(&mut self) {
        for t in self.tickets.iter().chain(self.home_tickets.iter()) {
            if !t.counterpart_id.trim().is_empty() && !t.counterpart_name.trim().is_empty() {
                self.entity_names
                    .companies
                    .entry(t.counterpart_id.clone())
                    .or_insert_with(|| t.counterpart_name.clone());
            }
        }
    }

    pub(super) fn seed_entity_names_from_core(&mut self) {
        if !self.own_agent_id.is_empty() && !self.own_user_name.is_empty() {
            self.entity_names
                .agents
                .insert(self.own_agent_id.clone(), self.own_user_name.clone());
        }
        if let Ok(agents) = self.service.load_cached_agents() {
            for (id, name) in agents {
                if !id.is_empty() && !name.trim().is_empty() {
                    self.entity_names.agents.insert(id, name);
                }
            }
        }
        if let Ok(lines) = self.service.load_cached_support_lines() {
            for line in &lines {
                if !line.id.is_empty() && !line.name.trim().is_empty() {
                    self.entity_names
                        .lines
                        .insert(line.id.clone(), line.name.clone());
                }
            }
            self.support_lines = lines;
        }
        for chat in &self.all_chats {
            match chat.kind {
                ChatKind::P2P | ChatKind::BusinessContact | ChatKind::SupportLineProvided => {
                    if !chat.target_id.is_empty() && !chat.title.trim().is_empty() {
                        self.entity_names
                            .agents
                            .entry(chat.target_id.clone())
                            .or_insert_with(|| chat.title.clone());
                    }
                }
                ChatKind::SupportLineReceived => {
                    let lid = chat.line_id.as_deref().unwrap_or(&chat.target_id);
                    if !lid.is_empty() && !chat.title.trim().is_empty() {
                        self.entity_names
                            .lines
                            .entry(lid.to_string())
                            .or_insert_with(|| chat.title.clone());
                    }
                }
                ChatKind::Conference => {}
            }
        }
    }

    pub(super) fn apply_last_message_to_chat(&mut self, chat_key: &str, msg: &ChatMessage) {
        let Some(chat) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) else {
            return;
        };
        chat.last_message_id = Some(msg.id.clone());
        chat.last_message_text = if msg.is_deleted() {
            "Сообщение удалено".to_string()
        } else if !msg.text.trim().is_empty() {
            msg.text.clone()
        } else if let Some(ref fname) = msg.file_name {
            format!("[Файл: {fname}]")
        } else {
            chat.last_message_text.clone()
        };
        chat.last_message_time = Some(msg.time.clone());
        chat.last_message_author_id =
            (!msg.author_id.trim().is_empty()).then(|| msg.author_id.clone());
        chat.last_message_author_name =
            (!msg.author_name.trim().is_empty()).then(|| msg.author_name.clone());
        chat.last_message_is_outgoing = msg.is_outgoing;
        chat.last_message_read_time = msg.read_time.clone();
        chat.last_message_type = Some(msg.msg_type);
        chat.last_message_raw = msg.raw_message.clone();
    }

    pub(super) fn enrich_chat_summaries(&mut self) {
        let own_id = self.own_agent_id.clone();
        for chat in &mut self.all_chats {
            let msg_type = chat.last_message_type.unwrap_or(1);
            let raw_text = chat
                .last_message_raw
                .as_deref()
                .unwrap_or(chat.last_message_text.as_str());
            if !needs_raw_xml_enrichment(msg_type, raw_text) {
                continue;
            }
            if msg_type == 2 && raw_text.contains("<filename>") {
                continue;
            }
            let author_id = chat.last_message_author_id.as_deref().unwrap_or("");
            if let Some(fmt) = format_system_message(
                msg_type,
                raw_text,
                author_id,
                chat.kind,
                &own_id,
                &self.entity_names,
            ) {
                if !fmt.list_preview.is_empty() {
                    chat.last_message_text = fmt.list_preview;
                }
            }
        }
    }

    pub(super) fn enrich_active_messages(&mut self) {
        let Some(ref key) = self.active_chat_key else {
            self.active_ticket_cards.clear();
            return;
        };
        let chat_kind = self
            .find_chat(key)
            .map(|c| c.kind)
            .unwrap_or(ChatKind::P2P);
        let own_id = self.own_agent_id.clone();
        let mut new_cards: HashMap<String, TicketCardVm> = HashMap::new();
        for msg in &mut self.active_messages {
            if msg.has_attachment() {
                continue;
            }
            let raw_text = msg.raw_message.as_deref().unwrap_or(msg.text.as_str());
            if !needs_raw_xml_enrichment(msg.msg_type, raw_text) {
                continue;
            }
            if let Some(fmt) = format_system_message(
                msg.msg_type,
                raw_text,
                &msg.author_id,
                chat_kind,
                &own_id,
                &self.entity_names,
            ) {
                msg.text = fmt.feed_text;
                if let Some(tref) = fmt.ticket_ref {
                    if !tref.ticket_id.is_empty()
                        && !self.ticket_details_cache.contains_key(&tref.ticket_id)
                    {
                        if let Ok(Some(cached)) =
                            self.service.load_cached_ticket_detail(&tref.ticket_id)
                        {
                            self.ticket_details_cache
                                .insert(tref.ticket_id.clone(), cached);
                        }
                    }
                    let detail = self.ticket_details_cache.get(&tref.ticket_id);
                    let summary = if !tref.ticket_id.is_empty() {
                        self.tickets.iter().find(|t| t.id == tref.ticket_id)
                    } else if !tref.number.is_empty() {
                        self.tickets.iter().find(|t| {
                            let n = t
                                .number
                                .split_once('-')
                                .map(|(_, r)| r.trim())
                                .unwrap_or(t.number.trim());
                            n == tref.number
                        })
                    } else {
                        None
                    };
                    let card = build_ticket_card_vm(&tref, detail, summary, &self.entity_names);
                    new_cards.insert(msg.id.clone(), card);
                }
            }
        }
        self.active_ticket_cards = new_cards;
    }

    pub(super) async fn hydrate_ticket_cards_for_active(&mut self, chat_key: &str) {
        let own_id = self.own_agent_id.clone();
        let chat_kind = self
            .find_chat(chat_key)
            .map(|c| c.kind)
            .unwrap_or(ChatKind::SupportLineProvided);

        let mut pending_ids: Vec<String> = Vec::new();
        for msg in self.active_messages.iter().rev() {
            if !matches!(msg.msg_type, 121..=124) {
                continue;
            }
            let raw_text = msg.raw_message.as_deref().unwrap_or(msg.text.as_str());
            if let Some(fmt) = format_system_message(
                msg.msg_type,
                raw_text,
                &msg.author_id,
                chat_kind,
                &own_id,
                &self.entity_names,
            ) {
                if let Some(tref) = fmt.ticket_ref {
                    if !tref.ticket_id.is_empty()
                        && !self.ticket_details_cache.contains_key(&tref.ticket_id)
                        && !self.fetched_ticket_ids.contains(&tref.ticket_id)
                        && !pending_ids.contains(&tref.ticket_id)
                    {
                        pending_ids.push(tref.ticket_id);
                        if pending_ids.len() >= 15 {
                            break;
                        }
                    }
                }
            }
        }

        if pending_ids.is_empty() {
            return;
        }

        let mut updated = false;
        for tid in pending_ids {
            self.fetched_ticket_ids.insert(tid.clone());
            if let Ok(Some(cached)) = self.service.load_cached_ticket_detail(&tid) {
                self.ticket_details_cache.insert(tid.clone(), cached);
                updated = true;
                continue;
            }
            match self.service.sync_ticket_detail(&tid).await {
                Ok(detail) => {
                    self.ticket_details_cache.insert(tid, detail);
                    updated = true;
                }
                Err(e) => {
                    warn!(ticket_id = %tid, error = %e, "Failed to sync ticket detail for chat card");
                }
            }
        }

        if updated && self.active_chat_key.as_deref() == Some(chat_key) {
            self.enrich_active_messages();
            self.emit_active_feed(true);
        }
    }

    pub(super) async fn cmd_login(
        &mut self,
        server_url: String,
        login: String,
        password: String,
        remember_me: bool,
    ) {
        (self.sink)(AppEvent::LoginBusy(true));
        self.set_connection(ConnectionState::Connecting);
        match self
            .service
            .login(&server_url, &login, &password, remember_me)
            .await
        {
            Ok(session) => {
                (self.sink)(AppEvent::LoginBusy(false));
                if self.demo_base_url.is_some() {
                    self.set_connection(ConnectionState::Connected);
                }
                self.apply_and_emit_session_ready(&session);
                if self.demo_base_url.is_none() {
                    self.start_realtime_or_polling();
                }
                self.cmd_refresh_chats().await;
            }
            Err(err) => {
                (self.sink)(AppEvent::LoginBusy(false));
                self.set_connection(ConnectionState::Disconnected);
                (self.sink)(AppEvent::LoginFailed {
                    message: err.user_message_ru(),
                });
            }
        }
    }

    pub(super) async fn emit_require_login(&mut self, message: Option<String>) {
        let detected = match self.service.detect_original_session().await {
            Ok(d) => d,
            Err(e) => {
                warn!(error = %e, "Failed to detect original 1C-Connect session");
                None
            }
        };
        let (original_login, original_running) = match detected {
            Some(s) => (Some(s.login), s.original_running),
            None => (None, false),
        };
        (self.sink)(AppEvent::RequireLogin {
            server_url: self.config.initial_server_url.clone(),
            message,
            original_login,
            original_running,
        });
    }

    pub(super) async fn cmd_login_from_original(&mut self, server_url: String) {
        (self.sink)(AppEvent::LoginBusy(true));
        self.set_connection(ConnectionState::Connecting);
        match self.service.login_from_original_connect(&server_url).await {
            Ok(session) => {
                (self.sink)(AppEvent::LoginBusy(false));
                if self.demo_base_url.is_some() {
                    self.set_connection(ConnectionState::Connected);
                }
                self.apply_and_emit_session_ready(&session);
                if self.demo_base_url.is_none() {
                    self.start_realtime_or_polling();
                }
                self.cmd_refresh_chats().await;
            }
            Err(err) => {
                (self.sink)(AppEvent::LoginBusy(false));
                self.set_connection(ConnectionState::Disconnected);
                (self.sink)(AppEvent::LoginFailed {
                    message: err.user_message_ru(),
                });
            }
        }
    }

    fn reset_in_memory_session_state(&mut self) {
        self.audio.stop();
        if let Ok(mut downloads) = self.active_downloads.lock() {
            for (_, handle) in downloads.drain() {
                handle.abort();
            }
        }
        self.media.clear_all();
        self.own_agent_id.clear();
        self.own_session_id.clear();
        self.own_user_name.clear();
        self.own_login.clear();
        self.own_profile = OwnProfile::default();
        self.auto_away_active = false;
        self.access_tickets = false;
        self.active_sessions_current = None;
        self.active_sessions_others.clear();
        self.last_own_presence_sessions_refresh = None;
        self.all_chats.clear();
        self.selected_client_line_id = None;
        self.support_lines.clear();
        self.search_query.clear();
        self.chat_search_query.clear();
        self.active_chat_key = None;
        self.active_messages.clear();
        self.active_pinned_messages.clear();
        self.has_more_history.clear();
        self.loading_history = false;
        self.presence.clear();
        self.typing_until.clear();
        self.composer_mode = ComposerMode::Normal;
        self.entity_names = EntityNames::default();
        self.active_ticket_cards.clear();
        self.ticket_details_cache.clear();
        self.fetched_ticket_ids.clear();
        self.tickets.clear();
        self.home_tickets.clear();
        self.home_tickets_loaded = false;
        self.ticket_system_data = connect_core::TicketSystemData::default();
        self.active_ticket_id = None;
    }

    pub(super) async fn force_logout_to_login(&mut self, message: Option<String>) {
        self.service.stop_realtime();
        if let Err(err) = self.service.clear_local_session_and_cache() {
            warn!(error = %err, "Failed to clear local session and cache during forced logout");
        }
        self.reset_in_memory_session_state();
        self.set_connection(ConnectionState::Disconnected);
        self.emit_require_login(message).await;
    }

    pub(super) async fn cmd_logout(&mut self) {
        self.audio.stop();
        self.service.stop_realtime();
        if let Err(err) = self.service.logout().await {
            warn!(error = %err, "Failed to clear session during logout");
        }
        self.reset_in_memory_session_state();
        self.set_connection(ConnectionState::Disconnected);
        self.emit_require_login(None).await;
    }

    fn start_realtime_or_polling(&mut self) {
        match self.service.start_realtime(self.rt_ev_tx.clone()) {
            Ok(true) => self.set_connection(ConnectionState::Connecting),
            Ok(false) => self.set_connection(ConnectionState::Polling),
            Err(e) => {
                warn!(error = %e, "Failed to start XMPP realtime");
                self.set_connection(ConnectionState::Polling);
            }
        }
    }

    pub(super) fn set_connection(&mut self, state: ConnectionState) {
        if self.connection != state {
            self.connection = state.clone();
            let online = self.connection.is_xmpp_connected();
            if let Some(ref mut cur) = self.active_sessions_current {
                if cur.is_online != online {
                    cur.is_online = online;
                    cur.subtitle = crate::state::format_device_subtitle(
                        online,
                        cur.end_at.as_deref(),
                        &cur.location_name,
                        true,
                    );
                    (self.sink)(AppEvent::ActiveSessionsUpdated {
                        loading: false,
                        current: Some(cur.clone()),
                        others: self.active_sessions_others.clone(),
                        error: None,
                        from_cache: false,
                    });
                }
            }
            (self.sink)(AppEvent::ConnectionChanged(state));
        }
    }


    pub(super) async fn handle_auth_failure(&mut self, err: ConnectError) {
        match self.service.try_reauthenticate().await {
            Ok(_) => {
                info!("Reauthenticated automatically");
                self.start_realtime_or_polling();
            }
            Err(_) => {
                self.force_logout_to_login(Some(err.user_message_ru())).await;
            }
        }
    }

}
