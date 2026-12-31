use connect_core::{ChatKind, ChatSummary};

use crate::format::{
    avatar_letter, color_index_for_name, format_chat_list_time, format_short_author_prefix,
    is_system_message, sanitize_chat_preview,
};
use crate::presence::{PresenceKind, PresenceTracker};
use crate::system_msg::is_ticket_msg_type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatFilterTab {
    #[default]
    All,
    Groups,
    Colleagues,
    Other,
}

impl ChatFilterTab {
    pub fn matches(&self, kind: ChatKind) -> bool {
        match self {
            ChatFilterTab::All => matches!(
                kind,
                ChatKind::P2P | ChatKind::Conference | ChatKind::BusinessContact
            ),
            ChatFilterTab::Groups => kind == ChatKind::Conference,
            ChatFilterTab::Colleagues => kind == ChatKind::P2P,
            ChatFilterTab::Other => kind == ChatKind::BusinessContact,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientLineVm {
    pub id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub avatar_letter: String,
    pub avatar_color_idx: i32,
    pub unread_count: i32,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatListItem {
    pub chat_key: String,
    pub kind: ChatKind,
    pub target_id: String,
    pub title: String,
    pub subtitle: String,
    pub avatar_url: Option<String>,
    pub avatar_letter: String,
    pub avatar_color_idx: i32,
    pub is_group: bool,
    pub is_mobile: bool,
    pub presence: PresenceKind,
    pub last_msg_prefix: String,
    pub last_msg_prefix_is_own: bool,
    pub last_msg_preview: String,
    pub last_msg_time_label: String,
    pub last_msg_time_raw: Option<String>,
    pub last_msg_is_outgoing: bool,
    pub last_msg_is_read: bool,
    pub unread_count: i32,
    pub is_pinned: bool,
    pub is_selected: bool,
    pub notifications_enabled: bool,
    pub birthday: Option<String>,
}

/// Builds a `ChatListItem` directly from `ChatSummary` metadata populated by `connect-core`.
pub fn build_chat_list_item(
    chat: &ChatSummary,
    presence: &PresenceTracker,
    selected_key: Option<&str>,
) -> ChatListItem {
    let is_group = chat.kind == ChatKind::Conference;
    let agent_presence = if is_group {
        PresenceKind::Offline
    } else {
        presence.effective_status(&chat.target_id)
    };
    let is_mobile = !is_group && presence.has_mobile_resource(&chat.target_id);

    let msg_type = chat.last_message_type.unwrap_or(1);
    let has_last_msg = chat.last_message_id.is_some()
        || !chat.last_message_text.trim().is_empty()
        || chat.last_message_author_id.is_some();

    let (prefix, prefix_is_own, is_outgoing, is_read, preview_raw) = if has_last_msg {
        let outgoing = chat.last_message_is_outgoing;
        let read = chat
            .last_message_read_time
            .as_deref()
            .map(str::trim)
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let is_ticket = is_ticket_msg_type(msg_type);
        let author_id = chat.last_message_author_id.as_deref().unwrap_or("");
        let author_name = chat.last_message_author_name.as_deref().unwrap_or("");
        let (p, own) = if is_system_message(msg_type, &chat.last_message_text) {
            (String::new(), false)
        } else if outgoing {
            ("Вы:".to_string(), true)
        } else if author_id == "00000000-0000-0000-0000-000000000000" {
            ("Администратор компании:".to_string(), false)
        } else if (is_ticket
            || is_group
            || matches!(
                chat.kind,
                ChatKind::SupportLineReceived | ChatKind::SupportLineProvided
            ))
            && !author_name.trim().is_empty()
        {
            (format_short_author_prefix(author_name), false)
        } else {
            (String::new(), false)
        };
        (p, own, outgoing, read, chat.last_message_text.clone())
    } else {
        (String::new(), false, false, false, String::new())
    };

    let subtitle = if is_group {
        match chat.member_count {
            Some(n) if n > 0 => crate::format::format_members_ru(n as usize),
            _ => chat.subtitle.clone(),
        }
    } else {
        chat.subtitle.clone()
    };

    let preview = sanitize_chat_preview(&preview_raw);
    let time_raw = chat.last_message_time.clone();

    ChatListItem {
        chat_key: chat.chat_key.clone(),
        kind: chat.kind,
        target_id: chat.target_id.clone(),
        title: chat.title.clone(),
        subtitle,
        avatar_url: chat.avatar_url.clone(),
        avatar_letter: avatar_letter(&chat.title),
        avatar_color_idx: color_index_for_name(&chat.title),
        is_group,
        is_mobile,
        presence: agent_presence,
        last_msg_prefix: prefix,
        last_msg_prefix_is_own: prefix_is_own,
        last_msg_preview: preview,
        last_msg_time_label: format_chat_list_time(time_raw.as_deref()),
        last_msg_time_raw: time_raw,
        last_msg_is_outgoing: is_outgoing,
        last_msg_is_read: is_read,
        unread_count: chat.unread_count.max(0),
        is_pinned: chat.pinned_position.is_some(),
        is_selected: selected_key == Some(chat.chat_key.as_str()),
        notifications_enabled: chat.notifications_enabled,
        birthday: chat.birthday.clone(),
    }
}
