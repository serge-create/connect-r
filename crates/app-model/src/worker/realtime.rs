use std::time::{Duration, Instant};
use connect_core::{ChatKind, ChatMessage, RealtimeEvent};
use crate::events::AppEvent;
use crate::format::format_short_author_prefix;
use crate::presence::PresenceKind;
use crate::state::{build_ticket_detail_vm, build_ticket_system_options_vm, ConnectionState, MessageItem};
use crate::system_msg::{format_system_message, needs_raw_xml_enrichment};

use super::WorkerState;

/// Decides whether an incoming message should trigger a desktop Toast + sound
/// notification, matching original 1C-Connect suppression rules:
/// - Never notify for outgoing messages.
/// - Suppress when own presence is `Dnd` (Do Not Disturb).
/// - Suppress when the target chat is muted.
/// - Suppress when the application window is focused AND the target chat is active.
pub(crate) fn should_emit_incoming_notification(
    is_outgoing: bool,
    window_focused: bool,
    is_active_chat: bool,
    own_presence: PresenceKind,
    chat_muted: bool,
) -> bool {
    if is_outgoing {
        return false;
    }
    if matches!(own_presence, PresenceKind::Dnd) {
        return false;
    }
    if chat_muted {
        return false;
    }
    if window_focused && is_active_chat {
        return false;
    }
    true
}

/// Decides whether an incoming `RealtimeEvent::Presence` stanza belongs to
/// another device of the current account and should trigger a debounced
/// background refresh of Active Devices (`GET v1/auth/login/`).
pub(crate) fn should_refresh_sessions_on_own_presence(
    own_agent_id: &str,
    own_session_id: &str,
    event_agent_id: &str,
    event_resource: &str,
    last_refresh: Option<Instant>,
    now: Instant,
) -> bool {
    if own_agent_id.is_empty() || event_agent_id != own_agent_id {
        return false;
    }
    if !own_session_id.is_empty() && event_resource == format!("desktop-{own_session_id}") {
        return false;
    }
    last_refresh
        .map(|prev| now.saturating_duration_since(prev) >= Duration::from_secs(3))
        .unwrap_or(true)
}

impl WorkerState {
    pub(super) fn cmd_inject_demo_incoming(&mut self, chat_key: String, text: String) {
        let now = chrono::Utc::now().to_rfc3339();
        let msg_id = format!("stream-{}", uuid::Uuid::new_v4().simple());
        let msg = ChatMessage {
            id: msg_id.clone(),
            chat_key: chat_key.clone(),
            author_id: "u-sidorov".to_string(),
            author_name: "Сидоров Алексей Викторович".to_string(),
            author_avatar_url: None,
            text: text.clone(),
            raw_message: None,
            time: now.clone(),
            read_time: None,
            state: "sent".to_string(),
            msg_type: 1,
            is_outgoing: false,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id: None,
            reply_preview: None,
            forward_from: None,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };
        self.apply_last_message_to_chat(&chat_key, &msg);
        let is_active = self.active_chat_key.as_deref() == Some(chat_key.as_str());
        if let Some(chat) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) {
            if !is_active {
                chat.unread_count += 1;
            }
        }
        self.emit_single_chat_update(&chat_key);
        if is_active {
            let show_author_name = self
                .active_messages
                .last()
                .map(|m| m.is_outgoing || m.author_id != msg.author_id)
                .unwrap_or(true);
            self.active_messages.push(msg.clone());
            let item = MessageItem {
                id: msg.id.clone(),
                chat_key: msg.chat_key.clone(),
                is_date_separator: false,
                date_label: String::new(),
                is_system: false,
                author_id: msg.author_id.clone(),
                author_name: msg.author_name.clone(),
                author_color_idx: crate::format::color_index_for_name(&msg.author_name),
                author_avatar_url: msg.author_avatar_url.clone(),
                author_letter: crate::format::avatar_letter(&msg.author_name),
                show_author_name,
                show_avatar: true,
                is_outgoing: false,
                text: msg.text.clone(),
                time_label: crate::format::format_message_time(&msg.time),
                time_raw: msg.time.clone(),
                is_read: false,
                is_edited: false,
                is_deleted: false,
                is_pinned: false,
                reply_to_id: String::new(),
                reply_author: String::new(),
                reply_preview: String::new(),
                forward_from: String::new(),
                has_file: false,
                is_image: false,
                is_audio: false,
                file_name: String::new(),
                file_size_label: String::new(),
                audio_duration_label: String::new(),
                local_path: String::new(),
                preview_url: None,
                file_downloaded: false,
                download_progress: -1,
                is_audio_playing: false,
                is_audio_paused: false,
                reactions: Vec::new(),
                ticket_card: None,
            };
            (self.sink)(AppEvent::MessageUpserted {
                chat_key: chat_key.clone(),
                item: Box::new(item),
            });
        }
        let is_visible_active = is_active && matches!(self.active_section, 1 | 2 | 4);
        let chat_muted = self
            .find_chat(&chat_key)
            .map(|c| !c.notifications_enabled)
            .unwrap_or(false);
        if should_emit_incoming_notification(
            msg.is_outgoing,
            self.window_focused,
            is_visible_active,
            self.own_presence,
            chat_muted,
        ) {
            let title = self
                .find_chat(&chat_key)
                .map(|c| c.title)
                .unwrap_or_else(|| msg.author_name.clone());
            let body = if !msg.text.trim().is_empty() {
                msg.text
            } else {
                msg.file_name.unwrap_or_else(|| "Вложение".to_string())
            };
            (self.sink)(AppEvent::IncomingNotification {
                title,
                body,
                chat_key,
            });
        }
    }


    pub(super) async fn handle_realtime_event(&mut self, ev: RealtimeEvent) {
        match ev {
            RealtimeEvent::Connected => {
                self.set_connection(ConnectionState::Connected);
                let _ = self.service.set_own_presence(self.own_presence.as_i32());
            }
            RealtimeEvent::Disconnected { reason } => {
                self.set_connection(ConnectionState::Reconnecting(reason.unwrap_or_default()));
            }
            RealtimeEvent::Message { chat_key, message } => {
                let mut msg = *message;
                let is_active = self.active_chat_key.as_deref() == Some(chat_key.as_str());
                let chat_kind = self
                    .find_chat(&chat_key)
                    .map(|c| c.kind)
                    .unwrap_or(ChatKind::P2P);

                let raw_text_for_fmt = msg.raw_message.as_deref().unwrap_or(msg.text.as_str());
                if needs_raw_xml_enrichment(msg.msg_type, raw_text_for_fmt) {
                    if let Some(fmt) = format_system_message(
                        msg.msg_type,
                        raw_text_for_fmt,
                        &msg.author_id,
                        chat_kind,
                        &self.own_agent_id,
                        &self.entity_names,
                    ) {
                        msg.text = fmt.list_preview;
                    }
                }

                self.apply_last_message_to_chat(&chat_key, &msg);
                if let Some(c) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) {
                    if !msg.is_outgoing && !is_active {
                        c.unread_count += 1;
                    }
                }
                self.emit_single_chat_update(&chat_key);

                if is_active {
                    self.typing_until.remove(&chat_key);
                    (self.sink)(AppEvent::TypingChanged {
                        chat_key: chat_key.clone(),
                        typing_text: String::new(),
                    });
                    if let Ok(msgs) = self.service.load_cached_messages(&chat_key) {
                        self.active_messages = msgs;
                        self.enrich_active_messages();
                        self.emit_active_feed(true);
                        self.queue_visible_previews();
                        if matches!(msg.msg_type, 121..=124) {
                            self.hydrate_ticket_cards_for_active(&chat_key).await;
                        }
                    }
                    if !msg.is_outgoing {
                        self.cmd_mark_as_read(chat_key.clone(), msg.id.clone()).await;
                    }
                }
                if !msg.is_outgoing
                    && msg.has_attachment()
                    && crate::state::should_auto_download(
                        chat_kind,
                        msg.file_size,
                        &self.auto_download_settings,
                    )
                {
                    self.spawn_auto_download_attachment(chat_key.clone(), msg.clone());
                }
                let is_visible_active = is_active && matches!(self.active_section, 1 | 2 | 4);
                let chat_muted = self
                    .find_chat(&chat_key)
                    .map(|c| !c.notifications_enabled)
                    .unwrap_or(false);
                if should_emit_incoming_notification(
                    msg.is_outgoing,
                    self.window_focused,
                    is_visible_active,
                    self.own_presence,
                    chat_muted,
                ) {
                    let title = self
                        .find_chat(&chat_key)
                        .map(|c| c.title)
                        .unwrap_or_else(|| msg.author_name.clone());
                    let body = if !msg.text.trim().is_empty() {
                        msg.text.clone()
                    } else {
                        msg.file_name.clone().unwrap_or_else(|| "Вложение".to_string())
                    };
                    (self.sink)(AppEvent::IncomingNotification {
                        title,
                        body,
                        chat_key,
                    });
                }
            }
            RealtimeEvent::MessageEcho { chat_key, .. }
            | RealtimeEvent::MessageUpdated { chat_key, .. }
            | RealtimeEvent::MessageRemoved { chat_key, .. }
            | RealtimeEvent::PinChanged { chat_key, .. }
            | RealtimeEvent::ReactionChanged { chat_key, .. }
            | RealtimeEvent::ReadReceipt { chat_key, .. } => {
                if self.active_chat_key.as_deref() == Some(chat_key.as_str()) {
                    if let Ok(msgs) = self.service.load_cached_messages(&chat_key) {
                        self.active_messages = msgs;
                        self.enrich_active_messages();
                        self.emit_active_feed(true);
                    }
                }
                if let Ok(chats) = self.service.load_cached_chats() {
                    self.all_chats = chats;
                    self.enrich_chat_summaries();
                    self.emit_single_chat_update(&chat_key);
                }
            }
            RealtimeEvent::ConferenceNotificationsChanged {
                chat_key,
                notifications_enabled,
            } => {
                if let Some(chat) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) {
                    chat.notifications_enabled = notifications_enabled;
                }
                self.emit_single_chat_update(&chat_key);
                if self.active_chat_key.as_deref() == Some(chat_key.as_str()) {
                    self.emit_active_header();
                }
            }
            RealtimeEvent::Typing {
                chat_key,
                agent_id,
                ..
            } => {
                if let Some(ck) = chat_key {
                    let name = self.service.resolve_agent_display_name(&agent_id);
                    let short = format_short_author_prefix(&name);
                    let label = if short.is_empty() {
                        "Печатает…".to_string()
                    } else {
                        format!("{} печатает…", short.trim_end_matches(':'))
                    };
                    self.typing_until
                        .insert(ck.clone(), (label.clone(), Instant::now() + Duration::from_secs(6)));
                    if self.active_chat_key.as_deref() == Some(ck.as_str()) {
                        (self.sink)(AppEvent::TypingChanged {
                            chat_key: ck,
                            typing_text: label,
                        });
                    }
                }
            }
            RealtimeEvent::Presence {
                agent_id,
                status,
                resource,
                in_call,
            } => {
                self.presence.update(&agent_id, &resource, status, in_call);
                let now = Instant::now();
                if should_refresh_sessions_on_own_presence(
                    &self.own_agent_id,
                    &self.own_session_id,
                    &agent_id,
                    &resource,
                    self.last_own_presence_sessions_refresh,
                    now,
                ) {
                    self.last_own_presence_sessions_refresh = Some(now);
                    self.cmd_refresh_active_sessions_silently().await;
                }
                let matching: Vec<String> = self
                    .all_chats
                    .iter()
                    .filter(|c| c.target_id == agent_id && c.kind != ChatKind::Conference)
                    .map(|c| c.chat_key.clone())
                    .collect();
                for ck in matching {
                    let pres = self.presence.effective_status(&agent_id);
                    let mob = self.presence.has_mobile_resource(&agent_id);
                    let sub = self
                        .find_chat(&ck)
                        .map(|c| format!("{} • {}", c.subtitle, pres.label_ru()))
                        .unwrap_or_default();
                    (self.sink)(AppEvent::PresenceChanged {
                        chat_key: ck.clone(),
                        presence: pres,
                        is_mobile: mob,
                        subtitle: sub,
                    });
                    if self.active_chat_key.as_deref() == Some(ck.as_str()) {
                        self.emit_active_header();
                    }
                }
            }
            RealtimeEvent::NeedsRefresh { chat_key } => {
                if let Some(ck) = chat_key {
                    if self.active_chat_key.as_deref() == Some(ck.as_str()) {
                        self.cmd_select_chat(ck).await;
                    }
                } else {
                    self.cmd_refresh_chats().await;
                }
            }
            RealtimeEvent::TicketChanged { ticket_id }
            | RealtimeEvent::TicketMessage { ticket_id, .. }
            | RealtimeEvent::TicketMessageUpdated { ticket_id, .. }
            | RealtimeEvent::TicketMessageRemoved { ticket_id, .. } => {
                if self.active_ticket_id.as_deref() == Some(ticket_id.as_str()) {
                    if let Ok(Some(detail)) = self.service.load_cached_ticket_detail(&ticket_id) {
                        self.ticket_details_cache
                            .insert(ticket_id.clone(), detail.clone());
                        (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                            &detail,
                            &self.own_agent_id,
                            &self.ticket_system_data,
                            &self.entity_names,
                        ))));
                    }
                }
            }
            RealtimeEvent::TicketDataChanged => {
                if let Ok(sys) = self.service.sync_ticket_system_data(None).await {
                    self.ticket_system_data = sys;
                    (self.sink)(AppEvent::TicketSystemDataUpdated(build_ticket_system_options_vm(
                        &self.ticket_system_data,
                    )));
                }
            }
            RealtimeEvent::SessionTokenKilled { token } => {
                let removed_sids: Vec<String> = self
                    .active_sessions_others
                    .iter()
                    .filter(|s| s.token == token && !s.session_id.is_empty())
                    .map(|s| s.session_id.clone())
                    .collect();
                let prev_len = self.active_sessions_others.len();
                self.active_sessions_others.retain(|s| s.token != token);
                for sid in removed_sids {
                    let _ = self.service.prune_cached_active_session(&sid).await;
                }
                if self.active_sessions_others.len() != prev_len {
                    (self.sink)(AppEvent::ActiveSessionsUpdated {
                        loading: false,
                        current: self.active_sessions_current.clone(),
                        others: self.active_sessions_others.clone(),
                        error: None,
                        from_cache: false,
                    });
                }
            }
            RealtimeEvent::SessionClosed { reason } => {
                if reason.requires_logout()
                    || matches!(reason, connect_core::SessionCloseReason::AuthFailed(_))
                {
                    self.force_logout_to_login(Some(reason.user_message_ru()))
                        .await;
                } else {
                    self.set_connection(ConnectionState::Reconnecting(reason.user_message_ru()));
                }
            }
        }
    }

    pub(super) fn prune_expired_typing(&mut self) {
        let now = Instant::now();
        let expired: Vec<String> = self
            .typing_until
            .iter()
            .filter(|(_, (_, until))| now >= *until)
            .map(|(k, _)| k.clone())
            .collect();
        for ck in expired {
            self.typing_until.remove(&ck);
            if self.active_chat_key.as_deref() == Some(ck.as_str()) {
                (self.sink)(AppEvent::TypingChanged {
                    chat_key: ck,
                    typing_text: String::new(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{should_emit_incoming_notification, should_refresh_sessions_on_own_presence};
    use crate::presence::PresenceKind;

    #[test]
    fn own_presence_triggers_debounced_active_sessions_refresh() {
        let t0 = Instant::now();
        // Foreign agent -> never triggers
        assert!(!should_refresh_sessions_on_own_presence(
            "me-1",
            "sid-1",
            "other-2",
            "android-9",
            None,
            t0
        ));
        // Own desktop resource echo -> ignored
        assert!(!should_refresh_sessions_on_own_presence(
            "me-1",
            "sid-1",
            "me-1",
            "desktop-sid-1",
            None,
            t0
        ));
        // Own mobile resource (first time) -> triggers
        assert!(should_refresh_sessions_on_own_presence(
            "me-1",
            "sid-1",
            "me-1",
            "android-phone",
            None,
            t0
        ));
        // Within 3s debounce window -> suppressed
        assert!(!should_refresh_sessions_on_own_presence(
            "me-1",
            "sid-1",
            "me-1",
            "ios-ipad",
            Some(t0),
            t0 + Duration::from_secs(2)
        ));
        // After 3s debounce window -> triggers again
        assert!(should_refresh_sessions_on_own_presence(
            "me-1",
            "sid-1",
            "me-1",
            "ios-ipad",
            Some(t0),
            t0 + Duration::from_secs(3)
        ));
    }

    #[test]
    fn notification_suppression_rules() {
        // Outgoing messages never notify
        assert!(!should_emit_incoming_notification(true, false, false, PresenceKind::Online, false));
        // Focused on the active chat -> suppressed
        assert!(!should_emit_incoming_notification(false, true, true, PresenceKind::Online, false));
        // Unfocused even on active chat -> notify
        assert!(should_emit_incoming_notification(false, false, true, PresenceKind::Online, false));
        // Focused on a different chat -> notify
        assert!(should_emit_incoming_notification(false, true, false, PresenceKind::Online, false));
        // DND suppresses notifications regardless of focus or active chat
        assert!(!should_emit_incoming_notification(false, false, false, PresenceKind::Dnd, false));
        assert!(!should_emit_incoming_notification(false, true, false, PresenceKind::Dnd, false));
        // Away / Offline / Online allow notifications when not focused on active chat
        assert!(should_emit_incoming_notification(false, false, false, PresenceKind::Away, false));
        // Muted chat suppresses notifications regardless of focus or presence
        assert!(!should_emit_incoming_notification(false, false, false, PresenceKind::Online, true));
    }
}
