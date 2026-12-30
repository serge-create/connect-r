use connect_core::{ChatKind, ChatMessage, ChatSummary, ForwardSource, QueryDirection, SendMessageOptions};
use tracing::warn;
use crate::events::AppEvent;
use crate::state::{ChatFilterTab, ComposerMode};

use super::{WorkerState, HISTORY_PAGE_SIZE};

impl WorkerState {
    pub(super) async fn cmd_send_message(&mut self, text: String) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let mode = std::mem::replace(&mut self.composer_mode, ComposerMode::Normal);
        (self.sink)(AppEvent::ComposerModeChanged(ComposerMode::Normal));

        let result = match mode {
            ComposerMode::Edit { message_id, .. } => {
                self.service.edit_message(&chat, &message_id, &trimmed).await
            }
            ComposerMode::Reply {
                message_id,
                author,
                preview,
            } => {
                let opts = SendMessageOptions {
                    reply_to_id: Some(message_id),
                    reply_preview: Some(format!("{author}: {preview}")),
                    forward: None,
                };
                self.service
                    .send_message_with_options(&chat, &trimmed, opts)
                    .await
            }
            ComposerMode::Normal | ComposerMode::Forward { .. } => {
                self.service
                    .send_message_with_options(&chat, &trimmed, SendMessageOptions::default())
                    .await
            }
        };

        match result {
            Ok(msgs) => {
                self.active_messages = msgs;
                self.enrich_active_messages();
                if let Some(last) = self.active_messages.last().cloned() {
                    self.apply_last_message_to_chat(&chat_key, &last);
                }
                self.emit_active_feed(true);
                self.emit_single_chat_update(&chat_key);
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

    pub(super) fn cmd_start_reply(&mut self, message_id: String) {
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id) else {
            return;
        };
        let preview = if !msg.text.trim().is_empty() {
            msg.text.chars().take(120).collect()
        } else {
            msg.file_name.clone().unwrap_or_else(|| "Вложение".to_string())
        };
        let mode = ComposerMode::Reply {
            message_id,
            author: msg.author_name.clone(),
            preview,
        };
        self.composer_mode = mode.clone();
        (self.sink)(AppEvent::ComposerModeChanged(mode));
    }

    fn section_for_chat(chat: &ChatSummary) -> i32 {
        match chat.kind {
            ChatKind::SupportLineReceived => 1,
            ChatKind::SupportLineProvided => 2,
            _ => 4,
        }
    }

    fn find_chat_for_person(&self, name: &str) -> Option<ChatSummary> {
        let target = name.trim().to_lowercase();
        if target.is_empty() {
            return None;
        }
        // 1. Exact P2P match by chat title
        if let Some(ch) = self
            .all_chats
            .iter()
            .find(|c| c.kind == ChatKind::P2P && c.title.trim().to_lowercase() == target)
        {
            return Some(ch.clone());
        }
        // 2. Match via entity_names.agents -> p2p:{agent_id}
        for (aid, display) in &self.entity_names.agents {
            if display.trim().to_lowercase() == target {
                let p2p_key = format!("p2p:{aid}");
                if let Some(ch) = self.all_chats.iter().find(|c| {
                    c.chat_key == p2p_key || (c.kind == ChatKind::P2P && c.target_id == *aid)
                }) {
                    return Some(ch.clone());
                }
            }
        }
        // 3. Partial P2P match (e.g. "Петров Алексей" <-> "Петров Алексей Викторович")
        if target.chars().count() >= 4 {
            if let Some(ch) = self.all_chats.iter().find(|c| {
                if c.kind != ChatKind::P2P {
                    return false;
                }
                let t = c.title.trim().to_lowercase();
                !t.is_empty() && (t.contains(&target) || target.contains(&t))
            }) {
                return Some(ch.clone());
            }
        }
        // 4. Client chat on provided support line
        if let Some(ch) = self.all_chats.iter().find(|c| {
            c.kind == ChatKind::SupportLineProvided
                && (c.title.trim().to_lowercase() == target
                    || (target.chars().count() >= 4
                        && c.title.trim().to_lowercase().contains(&target)))
        }) {
            return Some(ch.clone());
        }
        // 5. Any chat matching exact title
        self.all_chats
            .iter()
            .find(|c| c.title.trim().to_lowercase() == target)
            .cloned()
    }

    fn match_original_in_messages(
        messages: &[ChatMessage],
        preview: &str,
        author_hint: &str,
    ) -> Option<String> {
        let needle = preview.trim();
        if needle.is_empty() || needle == "Сообщение удалено" {
            return None;
        }
        let author_low = author_hint.trim().to_lowercase();
        let text_matches = |m: &ChatMessage| -> bool {
            let txt = m.text.trim();
            if txt.is_empty() {
                return false;
            }
            if txt == needle {
                return true;
            }
            let min_len = txt.len().min(needle.len());
            min_len >= 12 && (txt.starts_with(needle) || needle.starts_with(txt))
        };
        // Prefer exact non-forwarded message by matching author
        if !author_low.is_empty() {
            if let Some(m) = messages.iter().rev().find(|m| {
                m.forward_from.is_none()
                    && text_matches(m)
                    && {
                        let a = m.author_name.trim().to_lowercase();
                        !a.is_empty()
                            && (a == author_low
                                || a.contains(&author_low)
                                || author_low.contains(&a))
                    }
            }) {
                return Some(m.id.clone());
            }
        }
        // Fallback: any non-forwarded message matching text
        messages
            .iter()
            .rev()
            .find(|m| m.forward_from.is_none() && text_matches(m))
            .map(|m| m.id.clone())
    }

    fn find_forwarded_origin_in_cache(
        &self,
        preview: &str,
        author_hint: &str,
        preferred_chat_key: Option<&str>,
    ) -> Option<(String, String)> {
        if preview.trim().is_empty() {
            return None;
        }
        if let Some(pref_ck) = preferred_chat_key {
            if self.active_chat_key.as_deref() == Some(pref_ck) {
                if let Some(mid) =
                    Self::match_original_in_messages(&self.active_messages, preview, author_hint)
                {
                    return Some((pref_ck.to_string(), mid));
                }
            } else if let Ok(cached) = self.service.load_cached_messages(pref_ck) {
                if let Some(mid) = Self::match_original_in_messages(&cached, preview, author_hint) {
                    return Some((pref_ck.to_string(), mid));
                }
            }
        }
        if let Some(ref cur_ck) = self.active_chat_key {
            if Some(cur_ck.as_str()) != preferred_chat_key {
                if let Some(mid) =
                    Self::match_original_in_messages(&self.active_messages, preview, author_hint)
                {
                    return Some((cur_ck.clone(), mid));
                }
            }
        }
        for ch in &self.all_chats {
            if Some(ch.chat_key.as_str()) == preferred_chat_key
                || self.active_chat_key.as_deref() == Some(ch.chat_key.as_str())
            {
                continue;
            }
            if let Ok(cached) = self.service.load_cached_messages(&ch.chat_key) {
                if let Some(mid) = Self::match_original_in_messages(&cached, preview, author_hint) {
                    return Some((ch.chat_key.clone(), mid));
                }
            }
        }
        None
    }

    async fn switch_and_navigate(
        &mut self,
        chat: &ChatSummary,
        target_msg_id: Option<String>,
        fallback_preview: Option<(&str, &str)>,
    ) {
        let target_section = Self::section_for_chat(chat);
        if self.active_section != target_section {
            self.active_section = target_section;
            if target_section == 4 {
                self.filter_tab = ChatFilterTab::All;
            } else if target_section == 2 {
                if let Some(lid) = chat.line_id.as_deref().filter(|s| !s.is_empty()) {
                    self.selected_client_line_id = Some(lid.to_string());
                    self.emit_client_lines();
                }
            }
            self.emit_filtered_chats();
        }
        if self.active_chat_key.as_deref() != Some(chat.chat_key.as_str()) {
            self.cmd_select_chat(chat.chat_key.clone()).await;
        }
        let resolved_mid = target_msg_id.or_else(|| {
            fallback_preview.and_then(|(prev, author)| {
                Self::match_original_in_messages(&self.active_messages, prev, author)
            })
        });
        if let Some(mid) = resolved_mid {
            self.cmd_jump_to_message(mid).await;
        } else {
            (self.sink)(AppEvent::NavigateToChat {
                section: target_section,
                chat_key: chat.chat_key.clone(),
                message_id: None,
            });
        }
    }

    pub(super) async fn cmd_jump_to_message(&mut self, message_id: String) {
        let target_id = message_id.trim().to_string();
        if target_id.is_empty() {
            return;
        }
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        if self.active_messages.iter().any(|m| m.id == target_id) {
            (self.sink)(AppEvent::NavigateToChat {
                section: self.active_section,
                chat_key,
                message_id: Some(target_id),
            });
            return;
        }
        // Try loading older pages until found (bounded to 6 pages to avoid stalling)
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let mut found = false;
        for _ in 0..6 {
            if !self.has_more_history.get(&chat_key).copied().unwrap_or(true) {
                break;
            }
            let Some(oldest_time) = self.active_messages.first().map(|m| m.time.clone()) else {
                break;
            };
            let prev_len = self.active_messages.len();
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
                    let added = msgs.len().saturating_sub(prev_len);
                    self.has_more_history.insert(chat_key.clone(), added > 0);
                    if added == 0 {
                        break;
                    }
                    self.active_messages = msgs;
                    self.enrich_active_messages();
                    if self.active_messages.iter().any(|m| m.id == target_id) {
                        found = true;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        self.emit_active_feed(true);
        if found {
            (self.sink)(AppEvent::NavigateToChat {
                section: self.active_section,
                chat_key,
                message_id: Some(target_id),
            });
        } else {
            (self.sink)(AppEvent::InfoToast(
                "Исходное сообщение не найдено в истории чата".to_string(),
            ));
        }
    }

    pub(super) async fn cmd_open_reply_source(&mut self, source_message_id: String) {
        let Some(src) = self
            .active_messages
            .iter()
            .find(|m| m.id == source_message_id)
            .cloned()
        else {
            return;
        };
        if let Some(rid) = src.reply_to_id.as_deref().filter(|s| !s.trim().is_empty()) {
            self.cmd_jump_to_message(rid.to_string()).await;
            return;
        }
        // Forwarded message quote block: jump to original message if cached, else open P2P with forward author
        let author = src.forward_from.as_deref().unwrap_or("").trim().to_string();
        let preview = src.reply_preview.as_deref().unwrap_or("").trim().to_string();
        let p2p_chat = self.find_chat_for_person(&author);
        if let Some((orig_ck, orig_mid)) = self.find_forwarded_origin_in_cache(
            &preview,
            &author,
            p2p_chat.as_ref().map(|c| c.chat_key.as_str()),
        ) {
            if let Some(ch) = self.find_chat(&orig_ck) {
                self.switch_and_navigate(&ch, Some(orig_mid), None).await;
                return;
            }
        }
        if let Some(ch) = p2p_chat {
            self.switch_and_navigate(&ch, None, Some((&preview, &author)))
                .await;
            return;
        }
        (self.sink)(AppEvent::InfoToast(
            "Исходное сообщение не найдено".to_string(),
        ));
    }

    pub(super) async fn cmd_open_forward_source(&mut self, source_message_id: String) {
        let Some(src) = self
            .active_messages
            .iter()
            .find(|m| m.id == source_message_id)
            .cloned()
        else {
            return;
        };
        let author = src.forward_from.as_deref().unwrap_or("").trim().to_string();
        let preview = src.reply_preview.as_deref().unwrap_or("").trim().to_string();
        if author.is_empty() {
            return;
        }
        // 1. Like Telegram: open P2P with the forwarded author (and jump to original message if present there)
        if let Some(ch) = self.find_chat_for_person(&author) {
            let cached_mid = self
                .find_forwarded_origin_in_cache(&preview, &author, Some(&ch.chat_key))
                .filter(|(ck, _)| ck == &ch.chat_key)
                .map(|(_, mid)| mid);
            self.switch_and_navigate(&ch, cached_mid, Some((&preview, &author)))
                .await;
            return;
        }
        // 2. Fallback: if no P2P chat, try jumping to original message in any cached chat
        if let Some((orig_ck, orig_mid)) =
            self.find_forwarded_origin_in_cache(&preview, &author, None)
        {
            if let Some(ch) = self.find_chat(&orig_ck) {
                self.switch_and_navigate(&ch, Some(orig_mid), None).await;
                return;
            }
        }
        (self.sink)(AppEvent::InfoToast(format!(
            "Личный чат с «{author}» не найден"
        )));
    }

    pub(super) fn cmd_start_edit(&mut self, message_id: String) {
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id) else {
            return;
        };
        if !msg.is_outgoing || msg.is_deleted() {
            return;
        }
        let mode = ComposerMode::Edit {
            message_id,
            original_text: msg.text.clone(),
        };
        self.composer_mode = mode.clone();
        (self.sink)(AppEvent::ComposerModeChanged(mode));
    }

    pub(super) fn cmd_start_forward(&mut self, message_id: String) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id) else {
            return;
        };
        let preview = if !msg.text.trim().is_empty() {
            msg.text.chars().take(120).collect()
        } else {
            msg.file_name.clone().unwrap_or_else(|| "Вложение".to_string())
        };
        let mode = ComposerMode::Forward {
            from_chat_key: chat_key,
            from_type: chat.xmpp_chat_type().to_string(),
            from_id: chat.target_id,
            message_id,
            author: msg.author_name.clone(),
            preview,
            original_time: msg.time.clone(),
        };
        self.composer_mode = mode.clone();
        (self.sink)(AppEvent::ComposerModeChanged(mode));
    }

    pub(super) async fn cmd_forward_to(&mut self, target_chat_key: String, comment: String) {
        self.cmd_forward_messages_to(Vec::new(), vec![target_chat_key], comment)
            .await;
    }

    pub(super) async fn cmd_forward_messages_to(
        &mut self,
        message_ids: Vec<String>,
        target_chat_keys: Vec<String>,
        comment: String,
    ) {
        let mode = std::mem::replace(&mut self.composer_mode, ComposerMode::Normal);
        (self.sink)(AppEvent::ComposerModeChanged(ComposerMode::Normal));

        if target_chat_keys.is_empty() {
            return;
        }

        // Build ordered list of ForwardSource items from explicit message_ids, falling back to ComposerMode::Forward
        let mut sources: Vec<ForwardSource> = Vec::new();
        if !message_ids.is_empty() {
            if let Some(active_chat) = self
                .active_chat_key
                .as_deref()
                .and_then(|ck| self.find_chat(ck))
            {
                let from_type = active_chat.xmpp_chat_type().to_string();
                let from_id = active_chat.target_id.clone();
                for mid in &message_ids {
                    if let Some(msg) = self.active_messages.iter().find(|m| m.id == *mid) {
                        let preview = if !msg.text.trim().is_empty() {
                            msg.text.chars().take(120).collect()
                        } else {
                            msg.file_name
                                .clone()
                                .unwrap_or_else(|| "Вложение".to_string())
                        };
                        sources.push(ForwardSource {
                            from_type: from_type.clone(),
                            from_id: from_id.clone(),
                            message_id: msg.id.clone(),
                            label: msg.author_name.clone(),
                            original_text: preview,
                            original_time: msg.time.clone(),
                        });
                    }
                }
            }
        }
        if sources.is_empty() {
            if let ComposerMode::Forward {
                from_type,
                from_id,
                message_id,
                author,
                preview,
                original_time,
                ..
            } = mode
            {
                sources.push(ForwardSource {
                    from_type,
                    from_id,
                    message_id,
                    label: author,
                    original_text: preview,
                    original_time,
                });
            }
        }
        if sources.is_empty() {
            return;
        }

        let trimmed_comment = comment.trim();
        let mut sent_count = 0usize;
        let mut last_err: Option<String> = None;

        for target_chat_key in target_chat_keys {
            let Some(target) = self.find_chat(&target_chat_key) else {
                continue;
            };
            for (idx, src) in sources.iter().enumerate() {
                let body = if idx == 0 { trimmed_comment } else { "" };
                let opts = SendMessageOptions {
                    reply_to_id: None,
                    reply_preview: None,
                    forward: Some(src.clone()),
                };
                match self
                    .service
                    .send_message_with_options(&target, body, opts)
                    .await
                {
                    Ok(msgs) => {
                        sent_count += 1;
                        if let Some(last) = msgs.last().cloned() {
                            self.apply_last_message_to_chat(&target_chat_key, &last);
                        }
                        if self.active_chat_key.as_deref() == Some(target_chat_key.as_str()) {
                            self.active_messages = msgs;
                            self.enrich_active_messages();
                            self.emit_active_feed(true);
                        }
                        self.emit_single_chat_update(&target_chat_key);
                    }
                    Err(err) => {
                        last_err = Some(err.user_message_ru());
                    }
                }
            }
        }

        if sent_count > 0 {
            let toast = if sent_count == 1 {
                "Сообщение переслано".to_string()
            } else {
                format!("Переслано сообщений: {sent_count}")
            };
            (self.sink)(AppEvent::InfoToast(toast));
        } else if let Some(err_msg) = last_err {
            (self.sink)(AppEvent::ErrorToast(err_msg));
        }
    }

    pub(super) async fn cmd_delete_message(&mut self, message_id: String) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        match self.service.delete_message(&chat, &message_id).await {
            Ok(msgs) => {
                self.active_messages = msgs;
                self.enrich_active_messages();
                if let Ok(chats) = self.service.load_cached_chats() {
                    self.all_chats = chats;
                    self.enrich_chat_summaries();
                }
                self.emit_active_feed(true);
                self.emit_single_chat_update(&chat_key);
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_toggle_pin(&mut self, message_id: String) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let currently_pinned = self
            .active_messages
            .iter()
            .find(|m| m.id == message_id)
            .map(|m| m.is_pinned)
            .unwrap_or(false);
        match self
            .service
            .set_message_pinned(&chat, &message_id, !currently_pinned)
            .await
        {
            Ok(msgs) => {
                self.active_messages = msgs;
                if let Ok(pinned) = self.service.sync_pinned_messages(&chat).await {
                    self.active_pinned_messages = pinned;
                } else if !currently_pinned {
                    if let Some(m) = self.active_messages.iter().find(|m| m.id == message_id) {
                        self.active_pinned_messages.retain(|p| p.id != message_id);
                        self.active_pinned_messages.push(m.clone());
                    }
                } else {
                    self.active_pinned_messages.retain(|p| p.id != message_id);
                }
                self.emit_active_feed(true);
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_toggle_reaction(&mut self, message_id: String, emoji: String) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        match self
            .service
            .toggle_reaction(&chat, &message_id, &emoji)
            .await
        {
            Ok(msgs) => {
                self.active_messages = msgs;
                self.emit_active_feed(true);
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_mark_as_read(&mut self, chat_key: String, message_id: String) {
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        if let Err(err) = self.service.mark_as_read(&chat, &message_id).await {
            warn!(error = %err, "mark_as_read failed");
            return;
        }
        if let Some(c) = self.all_chats.iter_mut().find(|c| c.chat_key == chat_key) {
            c.unread_count = 0;
        }
        self.emit_single_chat_update(&chat_key);
    }

}
