use app_model::AppCommand;
use slint::{ComponentHandle, Model, SharedString};
use tracing::{info, warn};
use crate::bridge;
use crate::rich_text;
use super::CallbackContext;

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    let models = ctx.models;
    let ui_settings_rc = ctx.ui_settings_rc;
    let settings_path = ctx.settings_path;
    {
        let c = controller.clone();
        ui.on_send_clicked(move |text| {
            c.send(AppCommand::SendMessage {
                text: text.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_cancel_mode_clicked(move || {
            c.send(AppCommand::CancelComposerMode);
        });
    }
    {
        let c = controller.clone();
        ui.on_reply_message(move |id| {
            c.send(AppCommand::StartReply {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_jump_to_message(move |id| {
            c.send(AppCommand::JumpToMessage {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_open_reply_source(move |id| {
            c.send(AppCommand::OpenReplySource {
                source_message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_open_forward_source(move |id| {
            c.send(AppCommand::OpenForwardSource {
                source_message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_edit_message(move |id| {
            c.send(AppCommand::StartEdit {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_forward_message(move |id| {
            let id_s = id.to_string();
            m_rc.borrow_mut().pending_forward_msg_ids = vec![id_s.clone()];
            if let Some(w) = weak.upgrade() {
                w.set_forward_picker_open(true);
            }
            c.send(AppCommand::StartForward { message_id: id_s });
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_enter_selection_mode(move |id| {
            let id_s = id.to_string();
            let count = {
                let mut m = m_rc.borrow_mut();
                m.selected_msg_ids.clear();
                m.selected_msg_ids.insert(id_s.clone());
                if let Some(&idx) = m.msg_index.get(&id_s) {
                    if let Some(mut row) = m.messages.row_data(idx) {
                        row.selected = true;
                        m.messages.set_row_data(idx, row);
                    }
                }
                m.selected_msg_ids.len() as i32
            };
            if let Some(w) = weak.upgrade() {
                w.set_selection_mode(true);
                w.set_selected_count(count);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_toggle_message_select(move |id| {
            let id_s = id.to_string();
            let count = {
                let mut m = m_rc.borrow_mut();
                let now_selected = if m.selected_msg_ids.contains(&id_s) {
                    m.selected_msg_ids.remove(&id_s);
                    false
                } else {
                    m.selected_msg_ids.insert(id_s.clone());
                    true
                };
                if let Some(&idx) = m.msg_index.get(&id_s) {
                    if let Some(mut row) = m.messages.row_data(idx) {
                        row.selected = now_selected;
                        m.messages.set_row_data(idx, row);
                    }
                }
                m.selected_msg_ids.len() as i32
            };
            if let Some(w) = weak.upgrade() {
                w.set_selected_count(count);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_copy_selected_clicked(move || {
            let (count, text) = {
                let m = m_rc.borrow();
                bridge::format_selected_ui_messages(&m)
            };
            if count > 0 {
                bridge::write_clipboard_text(&text);
                bridge::show_transient_toast(
                    weak.clone(),
                    format!("Скопировано сообщений: {count}"),
                    false,
                );
            }
            {
                let mut m = m_rc.borrow_mut();
                for i in 0..m.messages.row_count() {
                    if let Some(mut row) = m.messages.row_data(i) {
                        if row.selected {
                            row.selected = false;
                            m.messages.set_row_data(i, row);
                        }
                    }
                }
                m.selected_msg_ids.clear();
            }
            if let Some(w) = weak.upgrade() {
                w.set_selection_mode(false);
                w.set_selected_count(0);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_forward_selected_clicked(move || {
            let ordered_ids: Vec<String> = {
                let mut m = m_rc.borrow_mut();
                let mut ids = Vec::new();
                for i in 0..m.messages.row_count() {
                    if let Some(mut row) = m.messages.row_data(i) {
                        if m.selected_msg_ids.contains(row.id.as_str()) {
                            ids.push(row.id.to_string());
                        }
                        if row.selected {
                            row.selected = false;
                            m.messages.set_row_data(i, row);
                        }
                    }
                }
                m.selected_msg_ids.clear();
                m.pending_forward_msg_ids = ids.clone();
                ids
            };
            if let Some(w) = weak.upgrade() {
                w.set_selection_mode(false);
                w.set_selected_count(0);
                if !ordered_ids.is_empty() {
                    w.set_forward_picker_open(true);
                }
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_cancel_selection_clicked(move || {
            let mut m = m_rc.borrow_mut();
            for i in 0..m.messages.row_count() {
                if let Some(mut row) = m.messages.row_data(i) {
                    if row.selected {
                        row.selected = false;
                        m.messages.set_row_data(i, row);
                    }
                }
            }
            m.selected_msg_ids.clear();
            if let Some(w) = weak.upgrade() {
                w.set_selection_mode(false);
                w.set_selected_count(0);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_picker_toggle_item(move |k| {
            let key = k.to_string();
            let count = {
                let mut m = m_rc.borrow_mut();
                if !m.picker_selected_keys.remove(&key) {
                    m.picker_selected_keys.insert(key);
                }
                bridge::rebuild_picker_items(&m);
                m.picker_selected_keys.len() as i32
            };
            if let Some(w) = weak.upgrade() {
                w.set_picker_selected_count(count);
            }
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        let is_demo = ctx.demo_mode;
        ui.on_picker_confirm_clicked(move || {
            let (keys, pending_ids): (Vec<String>, Vec<String>) = {
                let mut m = m_rc.borrow_mut();
                let v = m.picker_selected_keys.iter().cloned().collect();
                let ids = std::mem::take(&mut m.pending_forward_msg_ids);
                m.picker_selected_keys.clear();
                bridge::rebuild_picker_items(&m);
                (v, ids)
            };
            if let Some(w) = weak.upgrade() {
                if w.get_forward_picker_open() {
                    if !keys.is_empty() {
                        c.send(AppCommand::ForwardMessagesTo {
                            message_ids: pending_ids,
                            target_chat_keys: keys,
                            comment: String::new(),
                        });
                    }
                    w.set_forward_picker_open(false);
                } else {
                    w.set_create_group_open(false);
                    let msg = if is_demo {
                        "Группа создана (демо-режим)"
                    } else {
                        "Создание групп недоступно в этой версии"
                    };
                    bridge::show_transient_toast(weak.clone(), msg.to_string(), false);
                }
                w.set_picker_selected_count(0);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_copy_text(move |txt| {
            bridge::write_clipboard_text(txt.as_str());
            bridge::show_transient_toast(weak.clone(), "Скопировано в буфер обмена".to_string(), false);
        });
    }
    {
        let m_rc = models.clone();
        let s_rc = ui_settings_rc.clone();
        let weak = ui.as_weak();
        ui.on_emoji_category_selected(move |idx| {
            if let Some(w) = weak.upgrade() {
                bridge::set_emoji_category(&w, &m_rc.borrow(), idx, &s_rc.borrow().recent_emojis);
            }
        });
    }
    {
        let s_rc = ui_settings_rc.clone();
        let sp = settings_path.clone();
        ui.on_emoji_picked(move |em| {
            let e = em.to_string();
            let mut s = s_rc.borrow_mut();
            s.recent_emojis.retain(|x| x != &e);
            s.recent_emojis.insert(0, e);
            s.recent_emojis.truncate(35);
            s.save(&sp);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_composer_edited(move |t| {
            let ts = t.as_str();
            let show_mentions = ts.ends_with('@') || ts.contains(" @");
            if let Some(w) = weak.upgrade() {
                w.set_mentions_open(show_mentions && w.get_chat_is_group());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_mention_selected(move |short_name| {
            if let Some(w) = weak.upgrade() {
                let cur = w.get_composer_text().to_string();
                let updated = if let Some(pos) = cur.rfind('@') {
                    format!("{}@{} ", &cur[..pos], short_name)
                } else {
                    format!("{cur}@{short_name} ")
                };
                w.set_composer_text(SharedString::from(updated));
                w.set_mentions_open(false);
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_copy_message(move |id| {
            let id_s = id.to_string();
            let m = m_rc.borrow();
            if let Some(&idx) = m.msg_index.get(&id_s) {
                if let Some(row) = m.messages.row_data(idx) {
                    bridge::write_clipboard_text(row.text.as_str());
                    bridge::show_transient_toast(weak.clone(), "Текст скопирован".to_string(), false);
                }
            }
        });
    }
    {
        let c = controller.clone();
        ui.on_delete_message(move |id| {
            c.send(AppCommand::DeleteMessage {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_pin_message(move |id| {
            c.send(AppCommand::TogglePin {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_react_message(move |id, em| {
            c.send(AppCommand::ToggleReaction {
                message_id: id.to_string(),
                emoji: em.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        let is_demo = ctx.demo_mode;
        ui.on_link_clicked(move |url| {
            let url_s = url.to_string();
            info!(url = %url_s, "StyledText link clicked");
            match rich_text::classify_link_click(&url_s) {
                rich_text::LinkClickAction::Mention(target_name) => {
                    let resolved = {
                        let m = m_rc.borrow();
                        resolve_mention_chat(&target_name, is_demo, &m.raw_chats)
                    };
                    if let Some((chat_key, display)) = resolved {
                        c.send(AppCommand::SelectChat { chat_key });
                        bridge::show_transient_toast(
                            weak.clone(),
                            format!("Открыт чат: {display}"),
                            false,
                        );
                    } else {
                        bridge::show_transient_toast(
                            weak.clone(),
                            format!("Чат с «{target_name}» не найден"),
                            false,
                        );
                    }
                }
                rich_text::LinkClickAction::ExternalUrl(safe_url) => {
                    let _ = open::that(&safe_url);
                    bridge::show_transient_toast(
                        weak.clone(),
                        format!("Открыта ссылка: {safe_url}"),
                        false,
                    );
                }
                rich_text::LinkClickAction::Blocked => {
                    warn!(url = %url_s, "Blocked unsafe link");
                    bridge::show_transient_toast(
                        weak.clone(),
                        "Заблокирован переход по небезопасной ссылке".to_string(),
                        true,
                    );
                }
            }
        });
    }
}

pub(crate) fn resolve_mention_chat(
    target_name: &str,
    is_demo: bool,
    raw_chats: &[app_model::ChatListItem],
) -> Option<(String, String)> {
    let lower = target_name.trim().to_lowercase();
    if lower.chars().count() < 2 {
        return None;
    }
    if is_demo {
        let chat_key = if lower.contains("петрова") {
            "p2p:u-petrova"
        } else if lower.contains("сидоров") {
            "p2p:u-sidorov"
        } else if lower.contains("смирнов") {
            "p2p:u-smirnov"
        } else if lower.contains("козлова") {
            "p2p:u-kozlova"
        } else if lower.contains("волков") {
            "p2p:u-volkov"
        } else {
            return None;
        };
        return Some((chat_key.to_string(), target_name.trim().to_string()));
    }
    raw_chats
        .iter()
        .find(|ch| !ch.is_group && ch.title.trim().to_lowercase() == lower)
        .or_else(|| {
            raw_chats
                .iter()
                .find(|ch| !ch.is_group && ch.title.trim().to_lowercase().contains(&lower))
        })
        .or_else(|| {
            raw_chats
                .iter()
                .find(|ch| ch.title.trim().to_lowercase().contains(&lower))
        })
        .map(|ch| (ch.chat_key.clone(), ch.title.clone()))
}

#[cfg(test)]
mod tests {
    use super::resolve_mention_chat;

    #[test]
    fn resolve_mention_chat_rejects_short_and_unknown_demo_targets() {
        assert!(resolve_mention_chat("а", true, &[]).is_none());
        assert!(resolve_mention_chat("неизвестный", true, &[]).is_none());
        assert_eq!(
            resolve_mention_chat("Петрова Анна", true, &[]),
            Some(("p2p:u-petrova".to_string(), "Петрова Анна".to_string()))
        );
    }
}
