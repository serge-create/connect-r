use std::collections::{HashMap, HashSet};
use connect_core::{ChatKind, ChatMessage, ChatSummary, QueryDirection};
use crate::events::AppEvent;
use crate::format::format_members_ru;
use crate::presence::PresenceKind;
use crate::state::{build_chat_list_item, build_message_feed, compute_unread_counters, ChatListItem, ClientLineVm, ComposerMode, MessageItem, UnreadCounters};

use super::{WorkerState, HISTORY_PAGE_SIZE};

impl WorkerState {
    pub(super) async fn cmd_refresh_chats(&mut self) {
        match self.service.sync_chats().await {
            Ok(chats) => {
                self.all_chats = chats;
                self.seed_entity_names_from_core();
                self.enrich_chat_summaries();
                self.emit_client_lines();
                self.emit_filtered_chats();
            }
            Err(err) => {
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
                }
            }
        }
    }

    pub(super) async fn cmd_set_conference_notifications(
        &mut self,
        chat_id: String,
        enabled: bool,
    ) {
        let trimmed = chat_id.trim();
        let conf_id = trimmed.strip_prefix("conf:").unwrap_or(trimmed);
        if conf_id.is_empty() {
            return;
        }
        let chat_key = format!("conf:{conf_id}");
        match self
            .service
            .set_conference_notifications(conf_id, enabled)
            .await
        {
            Ok(effective) => {
                if let Some(chat) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) {
                    chat.notifications_enabled = effective;
                }
                self.emit_single_chat_update(&chat_key);
                if self.active_chat_key.as_deref() == Some(chat_key.as_str()) {
                    self.emit_active_header();
                }
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                if self.active_chat_key.as_deref() == Some(chat_key.as_str()) {
                    self.emit_active_header();
                }
                (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
            }
        }
    }

    pub(super) async fn cmd_set_clients_period_days(&mut self, days: u32) {
        let _ = self.service.set_clients_period_days(days);
        if !self.own_agent_id.is_empty() {
            self.cmd_refresh_chats().await;
        }
    }


    fn collect_provided_lines(&self) -> Vec<(String, String, Option<String>)> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<(String, String, Option<String>)> = Vec::new();
        for line in &self.support_lines {
            if line.is_provided && !line.id.is_empty() && seen.insert(line.id.clone()) {
                out.push((line.id.clone(), line.name.clone(), line.avatar_url.clone()));
            }
        }
        for chat in &self.all_chats {
            if chat.kind != ChatKind::SupportLineProvided {
                continue;
            }
            let Some(lid) = chat.line_id.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            if seen.insert(lid.to_string()) {
                let name = self
                    .entity_names
                    .lines
                    .get(lid)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        let s = chat
                            .subtitle
                            .strip_prefix("Линия:")
                            .unwrap_or(&chat.subtitle)
                            .trim();
                        (!s.is_empty()).then(|| s.to_string())
                    })
                    .unwrap_or_else(|| "Линия поддержки".to_string());
                out.push((lid.to_string(), name, None));
            }
        }
        out
    }

    pub(super) fn emit_client_lines(&mut self) {
        let raw_lines = self.collect_provided_lines();
        if raw_lines.is_empty() {
            self.selected_client_line_id = None;
            (self.sink)(AppEvent::ClientLinesUpdated {
                lines: Vec::new(),
                selected_line_name: String::new(),
                has_provided_lines: false,
            });
            return;
        }
        let valid_selected = self
            .selected_client_line_id
            .as_deref()
            .filter(|sel| raw_lines.iter().any(|(id, _, _)| id == sel))
            .map(ToString::to_string);
        let active_id = valid_selected.unwrap_or_else(|| raw_lines[0].0.clone());
        self.selected_client_line_id = Some(active_id.clone());

        let mut unread_by_line: HashMap<&str, i32> = HashMap::new();
        for chat in &self.all_chats {
            if chat.kind == ChatKind::SupportLineProvided {
                if let Some(lid) = chat.line_id.as_deref() {
                    *unread_by_line.entry(lid).or_insert(0) += chat.unread_count.max(0);
                }
            }
        }

        let mut selected_line_name = String::new();
        let lines: Vec<ClientLineVm> = raw_lines
            .into_iter()
            .map(|(id, name, avatar_url)| {
                let active = id == active_id;
                if active {
                    selected_line_name = name.clone();
                }
                let unread_count = unread_by_line.get(id.as_str()).copied().unwrap_or(0);
                ClientLineVm {
                    avatar_letter: crate::format::avatar_letter(&name),
                    avatar_color_idx: crate::format::color_index_for_name(&name),
                    id,
                    name,
                    avatar_url,
                    unread_count,
                    active,
                }
            })
            .collect();

        let has_provided_lines = !lines.is_empty();
        (self.sink)(AppEvent::ClientLinesUpdated {
            lines,
            selected_line_name,
            has_provided_lines,
        });
    }

    fn chat_matches_section_and_filter(&self, c: &ChatSummary) -> bool {
        let matches_section = match self.active_section {
            1 => c.kind == ChatKind::SupportLineReceived,
            2 => {
                c.kind == ChatKind::SupportLineProvided
                    && match self.selected_client_line_id.as_deref() {
                        Some(lid) if !lid.is_empty() => c.line_id.as_deref() == Some(lid),
                        _ => true,
                    }
            }
            _ => {
                matches!(
                    c.kind,
                    ChatKind::P2P | ChatKind::Conference | ChatKind::BusinessContact
                ) && self.filter_tab.matches(c.kind)
            }
        };
        if !matches_section {
            return false;
        }
        let q = self.search_query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        c.title.to_lowercase().contains(&q)
            || c.subtitle.to_lowercase().contains(&q)
            || c.last_message_text.to_lowercase().contains(&q)
    }

    fn unread_counters(&self) -> UnreadCounters {
        compute_unread_counters(&self.all_chats, &self.tickets, &self.home_tickets)
    }

    pub(super) fn emit_unread_counters(&self) {
        (self.sink)(AppEvent::UnreadCountersChanged(self.unread_counters()));
    }

    pub(super) fn emit_filtered_chats(&self) {
        let counters = self.unread_counters();
        let items: Vec<ChatListItem> = self
            .all_chats
            .iter()
            .filter(|c| self.chat_matches_section_and_filter(c))
            .map(|c| {
                build_chat_list_item(
                    c,
                    &self.presence,
                    self.active_chat_key.as_deref(),
                )
            })
            .collect();
        (self.sink)(AppEvent::ChatsReplaced {
            chats: items,
            total_unread: counters.total,
        });
        (self.sink)(AppEvent::UnreadCountersChanged(counters));
    }

    pub(super) fn emit_single_chat_update(&mut self, chat_key: &str) {
        let Some(chat) = self.all_chats.iter().find(|c| c.chat_key == chat_key).cloned() else {
            return;
        };
        if chat.kind == ChatKind::SupportLineProvided {
            self.emit_client_lines();
        }
        let counters = self.unread_counters();
        (self.sink)(AppEvent::UnreadCountersChanged(counters));
        if !self.chat_matches_section_and_filter(&chat) {
            return;
        }
        let item = build_chat_list_item(
            &chat,
            &self.presence,
            self.active_chat_key.as_deref(),
        );
        (self.sink)(AppEvent::ChatUpdated {
            chat: item,
            total_unread: counters.total,
        });
    }

    pub(super) fn find_chat(&self, chat_key: &str) -> Option<ChatSummary> {
        self.all_chats.iter().find(|c| c.chat_key == chat_key).cloned()
    }

    pub(super) fn emit_active_header(&self) {
        let Some(ref key) = self.active_chat_key else {
            return;
        };
        let Some(chat) = self.find_chat(key) else {
            return;
        };
        let is_group = chat.kind == ChatKind::Conference;
        let pres = if is_group {
            PresenceKind::Offline
        } else {
            self.presence.effective_status(&chat.target_id)
        };
        let subtitle = if is_group {
            if let Some(n) = chat.member_count.filter(|&c| c > 0) {
                format_members_ru(n as usize)
            } else {
                let mut authors = std::collections::HashSet::new();
                for m in &self.active_messages {
                    if !m.author_id.is_empty() {
                        authors.insert(m.author_id.as_str());
                    }
                }
                format_members_ru(authors.len().max(2))
            }
        } else {
            format!("{} • {}", chat.subtitle, pres.label_ru())
        };
        let typing_text = self
            .typing_until
            .get(key)
            .map(|(txt, _)| txt.clone())
            .unwrap_or_default();
        (self.sink)(AppEvent::ActiveChatHeader {
            chat_key: chat.chat_key,
            title: chat.title.clone(),
            subtitle,
            avatar_url: chat.avatar_url,
            avatar_letter: crate::format::avatar_letter(&chat.title),
            avatar_color_idx: crate::format::color_index_for_name(&chat.title),
            is_group,
            notifications_enabled: chat.notifications_enabled,
            presence: pres,
            typing_text,
        });
    }

    fn current_feed(&self) -> Vec<MessageItem> {
        let Some(ref key) = self.active_chat_key else {
            return Vec::new();
        };
        let is_group = self
            .find_chat(key)
            .map(|c| c.kind == ChatKind::Conference)
            .unwrap_or(false);
        let q = self.chat_search_query.trim().to_lowercase();
        let slice: Vec<ChatMessage> = if q.is_empty() {
            self.active_messages.clone()
        } else {
            self.active_messages
                .iter()
                .filter(|m| {
                    m.text.to_lowercase().contains(&q)
                        || m.file_name
                            .as_deref()
                            .map(|f| f.to_lowercase().contains(&q))
                            .unwrap_or(false)
                })
                .cloned()
                .collect()
        };
        let playing = self.audio.current_playing();
        let mut items = build_message_feed(
            key,
            is_group,
            &self.own_agent_id,
            &slice,
            playing.as_deref(),
            &self.active_ticket_cards,
        );
        let msg_by_id: HashMap<&str, &ChatMessage> =
            slice.iter().map(|m| (m.id.as_str(), m)).collect();
        let base_downloads = self.resolved_downloads_dir();
        for item in &mut items {
            if item.has_file || item.is_image || item.is_audio {
                if let Some(raw) = msg_by_id.get(item.id.as_str()) {
                    item.file_downloaded =
                        crate::state::is_attachment_downloaded_in(&base_downloads, raw);
                }
            }
        }
        items
    }

    pub(super) fn emit_active_feed(&self, reset: bool) {
        let Some(ref key) = self.active_chat_key else {
            return;
        };
        let items = self.current_feed();
        let has_more = *self.has_more_history.get(key).unwrap_or(&true);
        if reset {
            (self.sink)(AppEvent::MessagesReplaced {
                chat_key: key.clone(),
                items,
                has_more,
            });
        }
        self.emit_pinned_summary();
    }

    fn emit_pinned_summary(&self) {
        let Some(ref key) = self.active_chat_key else {
            return;
        };
        let mut seen: HashSet<&str> = HashSet::new();
        let mut pinned: Vec<&ChatMessage> = Vec::new();
        for m in self.active_pinned_messages.iter() {
            if seen.insert(m.id.as_str()) {
                pinned.push(m);
            }
        }
        for m in self.active_messages.iter().filter(|m| m.is_pinned) {
            if seen.insert(m.id.as_str()) {
                pinned.push(m);
            }
        }
        pinned.sort_by(|a, b| a.time.cmp(&b.time));
        if let Some(last) = pinned.last() {
            let preview = if !last.text.trim().is_empty() {
                last.text.trim().to_string()
            } else {
                last.file_name.clone().unwrap_or_else(|| "Вложение".to_string())
            };
            (self.sink)(AppEvent::PinnedMessagesUpdated {
                chat_key: key.clone(),
                message_id: last.id.clone(),
                preview,
                count: pinned.len(),
            });
        } else {
            (self.sink)(AppEvent::PinnedMessagesUpdated {
                chat_key: key.clone(),
                message_id: String::new(),
                preview: String::new(),
                count: 0,
            });
        }
    }

    pub(super) async fn cmd_select_chat(&mut self, chat_key: String) {
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let prev_key = self.active_chat_key.replace(chat_key.clone());
        if prev_key.as_deref() != Some(chat_key.as_str()) {
            self.chat_search_query.clear();
        }
        if let Some(pk) = prev_key {
            if pk != chat_key {
                self.emit_single_chat_update(&pk);
            }
        }
        self.composer_mode = ComposerMode::Normal;
        (self.sink)(AppEvent::ComposerModeChanged(ComposerMode::Normal));
        self.emit_single_chat_update(&chat_key);

        // 1. Show cached messages immediately
        self.active_ticket_cards.clear();
        self.active_pinned_messages.clear();
        if let Ok(cached) = self.service.load_cached_messages(&chat_key) {
            self.active_messages = cached;
            self.enrich_active_messages();
            self.emit_active_header();
            self.emit_active_feed(true);
            self.queue_visible_previews();
        } else {
            self.active_messages.clear();
            self.emit_active_header();
            self.emit_active_feed(true);
        }

        // 2. Sync fresh latest page from server
        match self
            .service
            .sync_chat_history(&chat, None, QueryDirection::Previous, HISTORY_PAGE_SIZE)
            .await
        {
            Ok(msgs) => {
                if self.active_chat_key.as_deref() != Some(chat_key.as_str()) {
                    return;
                }
                let prev_len = self.active_messages.len();
                self.active_messages = msgs;
                self.enrich_active_messages();
                if let Some(last) = self.active_messages.last().cloned() {
                    self.apply_last_message_to_chat(&chat_key, &last);
                    self.enrich_chat_summaries();
                }
                let has_more = self.active_messages.len() >= HISTORY_PAGE_SIZE as usize
                    || (self.demo_base_url.is_some() && prev_len < 1050 && chat.target_id == "u-sidorov");
                self.has_more_history.insert(chat_key.clone(), has_more);
                if let Ok(pinned) = self.service.sync_pinned_messages(&chat).await {
                    if self.active_chat_key.as_deref() == Some(chat_key.as_str()) {
                        let pinned_ids: HashSet<String> =
                            pinned.iter().map(|m| m.id.clone()).collect();
                        for m in &mut self.active_messages {
                            if pinned_ids.contains(&m.id) {
                                m.is_pinned = true;
                            }
                        }
                        self.active_pinned_messages = pinned;
                    }
                }
                self.emit_active_header();
                self.emit_active_feed(true);
                self.emit_single_chat_update(&chat_key);
                self.queue_visible_previews();
                self.hydrate_ticket_cards_for_active(&chat_key).await;

                if chat.unread_count > 0 {
                    if let Some(last_id) = self.active_messages.last().map(|m| m.id.clone()) {
                        self.cmd_mark_as_read(chat_key, last_id).await;
                    }
                }
            }
            Err(err) => {
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
                }
            }
        }
    }

    pub(super) async fn cmd_load_older(&mut self, chat_key: String) {
        if self.loading_history || self.active_chat_key.as_deref() != Some(chat_key.as_str()) {
            return;
        }
        if !self.has_more_history.get(&chat_key).copied().unwrap_or(true) {
            return;
        }
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let Some(oldest_time) = self.active_messages.first().map(|m| m.time.clone()) else {
            return;
        };
        self.loading_history = true;
        let old_feed_len = self.current_feed().len();
        let old_msg_len = self.active_messages.len();

        match self
            .service
            .sync_chat_history(
                &chat,
                Some(&oldest_time),
                QueryDirection::Previous,
                HISTORY_PAGE_SIZE,
            )
            .await
        {
            Ok(msgs) => {
                let added_msgs = msgs.len().saturating_sub(old_msg_len);
                let has_more = added_msgs > 0;
                self.has_more_history.insert(chat_key.clone(), has_more);
                if self.active_chat_key.as_deref() == Some(chat_key.as_str()) && added_msgs > 0 {
                    self.active_messages = msgs;
                    self.enrich_active_messages();
                    let new_feed = self.current_feed();
                    let added_count = new_feed.len().saturating_sub(old_feed_len);
                    (self.sink)(AppEvent::MessagesPrepended {
                        chat_key: chat_key.clone(),
                        items: new_feed,
                        added_count,
                        has_more,
                    });
                    self.queue_visible_previews();
                    self.hydrate_ticket_cards_for_active(&chat_key).await;
                }
            }
            Err(err) => {
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                }
            }
        }
        self.loading_history = false;
    }

}
