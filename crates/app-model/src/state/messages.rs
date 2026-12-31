use std::collections::{BTreeMap, HashMap};

use connect_core::ChatMessage;

use crate::format::{
    avatar_letter, color_index_for_name, date_group_key, format_audio_duration,
    format_date_separator, format_file_size_ru, format_message_time, is_system_message,
};

use super::tickets::TicketCardVm;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerMode {
    Normal,
    Reply {
        message_id: String,
        author: String,
        preview: String,
    },
    Edit {
        message_id: String,
        original_text: String,
    },
    Forward {
        from_chat_key: String,
        from_type: String,
        from_id: String,
        message_id: String,
        author: String,
        preview: String,
        original_time: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionSummary {
    pub emoji: String,
    pub count: usize,
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageItem {
    pub id: String,
    pub chat_key: String,
    pub is_date_separator: bool,
    pub date_label: String,
    pub is_system: bool,
    pub author_id: String,
    pub author_name: String,
    pub author_color_idx: i32,
    pub author_avatar_url: Option<String>,
    pub author_letter: String,
    pub show_author_name: bool,
    pub show_avatar: bool,
    pub is_outgoing: bool,
    pub text: String,
    pub time_label: String,
    pub time_raw: String,
    pub is_read: bool,
    pub is_edited: bool,
    pub is_deleted: bool,
    pub is_pinned: bool,
    pub reply_to_id: String,
    pub reply_author: String,
    pub reply_preview: String,
    pub forward_from: String,
    pub has_file: bool,
    pub is_image: bool,
    pub is_audio: bool,
    pub file_name: String,
    pub file_size_label: String,
    pub audio_duration_label: String,
    pub local_path: String,
    pub preview_url: Option<String>,
    pub file_downloaded: bool,
    pub download_progress: i32, // -1 idle, 0..=100 active
    pub is_audio_playing: bool,
    pub is_audio_paused: bool,
    pub reactions: Vec<ReactionSummary>,
    pub ticket_card: Option<TicketCardVm>,
}

impl MessageItem {
    pub fn date_separator(chat_key: &str, date_key: &str, date_label: String) -> Self {
        Self {
            id: format!("__date__:{date_key}"),
            chat_key: chat_key.to_string(),
            is_date_separator: true,
            date_label,
            is_system: false,
            author_id: String::new(),
            author_name: String::new(),
            author_color_idx: 0,
            author_avatar_url: None,
            author_letter: String::new(),
            show_author_name: false,
            show_avatar: false,
            is_outgoing: false,
            text: String::new(),
            time_label: String::new(),
            time_raw: String::new(),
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
        }
    }
}

pub use connect_core::is_dangerous_extension;

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let upper = stem.trim_end().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn sanitize_file_name(name: &str) -> String {
    const MAX_NAME_CHARS: usize = 100;
    const MAX_PRESERVED_EXT_CHARS: usize = 16;
    let cleaned: String = name
        .chars()
        .filter(|c| !is_bidi_control(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut trimmed = cleaned
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();
    if trimmed.is_empty() {
        return "file".to_string();
    }

    let stem = trimmed.split('.').next().unwrap_or("");
    if is_windows_reserved_stem(stem) {
        trimmed.insert(0, '_');
    }

    if trimmed.chars().count() > MAX_NAME_CHARS {
        if let Some((stem_part, ext_part)) = trimmed.rsplit_once('.') {
            let ext_clean = ext_part.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
            if !stem_part.is_empty() && !ext_clean.is_empty() {
                let preserved_ext: String = if ext_clean.chars().count() <= MAX_PRESERVED_EXT_CHARS
                {
                    ext_clean.to_string()
                } else {
                    // Truncate overlong extensions instead of dropping them so inner
                    // extensions (e.g. `.exe` / `.html`) can never become the final extension.
                    ext_clean
                        .chars()
                        .map(|c| if c.is_whitespace() { '_' } else { c })
                        .take(MAX_PRESERVED_EXT_CHARS)
                        .collect()
                };
                let ext_with_dot_chars = preserved_ext.chars().count() + 1;
                let keep = MAX_NAME_CHARS.saturating_sub(ext_with_dot_chars).max(1);
                let prefix: String = stem_part.chars().take(keep).collect();
                let prefix = prefix.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
                let mut candidate = if prefix.is_empty() {
                    format!("file.{preserved_ext}")
                } else {
                    format!("{prefix}.{preserved_ext}")
                };
                if is_windows_reserved_stem(candidate.split('.').next().unwrap_or("")) {
                    candidate.insert(0, '_');
                }
                return candidate;
            }
        }
        let truncated: String = trimmed.chars().take(MAX_NAME_CHARS).collect();
        let mut truncated = truncated
            .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
            .to_string();
        if truncated.is_empty() {
            return "file".to_string();
        }
        if is_windows_reserved_stem(truncated.split('.').next().unwrap_or("")) {
            truncated.insert(0, '_');
        }
        return truncated;
    }

    trimmed
}

pub fn sanitize_path_component(raw: &str) -> String {
    const MAX_COMP_CHARS: usize = 32;
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();
    if trimmed.is_empty() {
        return "item".to_string();
    }
    let mut bounded = if trimmed.len() > MAX_COMP_CHARS {
        let hash = connect_core::md5_hex(raw);
        let prefix = trimmed[..23].trim_end_matches(['.', '_']);
        if prefix.is_empty() {
            format!("item_{}", &hash[..8])
        } else {
            format!("{prefix}_{}", &hash[..8])
        }
    } else {
        trimmed
    };
    if is_windows_reserved_stem(bounded.split('.').next().unwrap_or("")) {
        bounded.insert(0, '_');
    }
    bounded
}

pub fn expected_download_path_in(
    base_downloads_dir: &std::path::Path,
    msg: &ChatMessage,
) -> std::path::PathBuf {
    let raw_name = msg
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}.bin", msg.id));
    let fname = sanitize_file_name(&raw_name);
    let chat_dir = sanitize_path_component(&msg.chat_key);
    let msg_dir = sanitize_path_component(&msg.id);
    base_downloads_dir.join(chat_dir).join(msg_dir).join(fname)
}

pub fn expected_download_path(media_dir: &std::path::Path, msg: &ChatMessage) -> std::path::PathBuf {
    expected_download_path_in(&media_dir.join("downloads"), msg)
}

pub const ALLOWED_AUDIO_EXTENSIONS: &[&str] = &[
    "ogg", "opus", "mp3", "wav", "m4a", "aac", "oga", "flac",
];

/// Returns `true` strictly when `path` ends with an extension from the audio
/// playback allowlist (`ogg/opus/mp3/wav/m4a/aac/oga/flac`), stripping BiDi/control
/// characters and trailing dots/spaces first.
pub fn has_allowed_audio_extension(path: &std::path::Path) -> bool {
    let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let stripped: String = raw_name
        .chars()
        .filter(|&c| !is_bidi_control(c) && !c.is_control())
        .collect();
    let normalized = stripped.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    let Some((_, ext)) = normalized.rsplit_once('.') else {
        return false;
    };
    let ext_lower = ext.to_ascii_lowercase();
    ALLOWED_AUDIO_EXTENSIONS.contains(&ext_lower.as_str())
}

/// Returns `true` only when `msg` is genuinely a safe audio attachment whose
/// filename (if present) has an extension in `ALLOWED_AUDIO_EXTENSIONS`.
pub fn is_safe_audio_message(msg: &ChatMessage) -> bool {
    if !msg.is_audio_attachment() {
        return false;
    }
    match msg
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => has_allowed_audio_extension(std::path::Path::new(name)),
        None => msg.audio_duration.is_some(),
    }
}

pub fn expected_audio_path(media_dir: &std::path::Path, msg: &ChatMessage) -> std::path::PathBuf {
    let chat_dir = sanitize_path_component(&msg.chat_key);
    let msg_dir = sanitize_path_component(&msg.id);
    let fallback_name = format!("{}.ogg", sanitize_path_component(&msg.id));
    let fname = msg
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_file_name)
        .filter(|safe| has_allowed_audio_extension(std::path::Path::new(safe)))
        .unwrap_or(fallback_name);
    media_dir
        .join("audio")
        .join(chat_dir)
        .join(msg_dir)
        .join(fname)
}

pub fn is_attachment_downloaded_in(
    base_downloads_dir: &std::path::Path,
    msg: &ChatMessage,
) -> bool {
    if !msg.has_attachment() {
        return false;
    }
    if let Some(ref lp) = msg.local_path {
        if !lp.trim().is_empty() && std::path::Path::new(lp).exists() {
            return true;
        }
    }
    expected_download_path_in(base_downloads_dir, msg).exists()
}

pub fn is_attachment_downloaded(media_dir: &std::path::Path, msg: &ChatMessage) -> bool {
    is_attachment_downloaded_in(&media_dir.join("downloads"), msg)
}

/// Converts raw `ChatMessage` sequence into display feed items with date separators,
/// system message classification, embedded ticket cards, and burst author/avatar grouping
/// matching original client.
pub fn build_message_feed(
    chat_key: &str,
    is_group: bool,
    own_agent_id: &str,
    messages: &[ChatMessage],
    playing_audio_id: Option<&str>,
    ticket_cards: &HashMap<String, TicketCardVm>,
) -> Vec<MessageItem> {
    let mut items: Vec<MessageItem> = Vec::with_capacity(messages.len() + 8);
    let mut prev_date_key = String::new();

    for msg in messages {
        if matches!(msg.msg_type, 102..=104) {
            continue;
        }
        let dk = date_group_key(&msg.time);
        if !dk.is_empty() && dk != prev_date_key {
            items.push(MessageItem::date_separator(
                chat_key,
                &dk,
                format_date_separator(&msg.time),
            ));
            prev_date_key = dk;
        }

        let ticket_card = ticket_cards.get(&msg.id).cloned();
        let system = ticket_card.is_none()
            && !msg.is_deleted()
            && !msg.has_attachment()
            && is_system_message(msg.msg_type, &msg.text);
        let reactions = aggregate_reactions(&msg.reactions, own_agent_id);
        let is_image = msg.is_image_attachment();
        let is_audio = !is_image && is_safe_audio_message(msg);
        let file_name = msg.file_name.clone().unwrap_or_else(|| {
            if msg.has_attachment() {
                "Вложение".to_string()
            } else {
                String::new()
            }
        });
        let (reply_author, reply_preview) = split_reply_preview(msg.reply_preview.as_deref());

        let text = if msg.is_deleted() {
            "Сообщение удалено".to_string()
        } else {
            let trimmed = msg.text.trim();
            if msg.has_attachment()
                && (trimmed.starts_with("[Файл:")
                    || trimmed == "[Вложение]"
                    || trimmed == "[Сообщение]")
            {
                String::new()
            } else {
                trimmed.to_string()
            }
        };

        items.push(MessageItem {
            id: msg.id.clone(),
            chat_key: msg.chat_key.clone(),
            is_date_separator: false,
            date_label: String::new(),
            is_system: system,
            author_id: msg.author_id.clone(),
            author_name: msg.author_name.clone(),
            author_color_idx: color_index_for_name(&msg.author_name),
            author_avatar_url: msg.author_avatar_url.clone(),
            author_letter: avatar_letter(&msg.author_name),
            show_author_name: false,
            show_avatar: false,
            is_outgoing: msg.is_outgoing,
            text,
            time_label: format_message_time(&msg.time),
            time_raw: msg.time.clone(),
            is_read: msg.read_time.is_some(),
            is_edited: msg.is_edited,
            is_deleted: msg.is_deleted(),
            is_pinned: msg.is_pinned,
            reply_to_id: msg.reply_to_id.clone().unwrap_or_default(),
            reply_author,
            reply_preview,
            forward_from: msg.forward_from.clone().unwrap_or_default(),
            has_file: msg.has_attachment() && !is_image && !is_audio,
            is_image,
            is_audio,
            file_name,
            file_size_label: format_file_size_ru(msg.file_size),
            audio_duration_label: format_audio_duration(msg.audio_duration),
            local_path: msg.local_path.clone().unwrap_or_default(),
            preview_url: msg.preview_url.clone(),
            file_downloaded: false,
            download_progress: -1,
            is_audio_playing: playing_audio_id == Some(msg.id.as_str()),
            is_audio_paused: false,
            reactions,
            ticket_card,
        });
    }

    let len = items.len();
    for i in 0..len {
        if items[i].is_date_separator || items[i].is_system {
            continue;
        }
        let same_prev = i > 0
            && !items[i - 1].is_date_separator
            && !items[i - 1].is_system
            && items[i - 1].is_outgoing == items[i].is_outgoing
            && items[i - 1].author_id == items[i].author_id;
        let same_next = i + 1 < len
            && !items[i + 1].is_date_separator
            && !items[i + 1].is_system
            && items[i + 1].is_outgoing == items[i].is_outgoing
            && items[i + 1].author_id == items[i].author_id;

        items[i].show_author_name = is_group && !items[i].is_outgoing && !same_prev;
        items[i].show_avatar = !same_next;
    }

    items
}

pub fn aggregate_reactions(
    reactions: &[connect_core::MessageReaction],
    own_agent_id: &str,
) -> Vec<ReactionSummary> {
    let mut map: BTreeMap<String, (usize, bool)> = BTreeMap::new();
    for r in reactions {
        let entry = map.entry(r.value.clone()).or_insert((0, false));
        entry.0 += 1;
        if r.user_id == own_agent_id {
            entry.1 = true;
        }
    }
    map.into_iter()
        .map(|(emoji, (count, own))| ReactionSummary { emoji, count, own })
        .collect()
}

fn split_reply_preview(raw: Option<&str>) -> (String, String) {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (String::new(), String::new());
    };
    if let Some((author, rest)) = s.split_once(':') {
        let a = author.trim();
        let r = rest.trim();
        if !a.is_empty() && a.chars().count() <= 40 && !r.is_empty() {
            return (a.to_string(), r.to_string());
        }
    }
    ("Ответ".to_string(), s.to_string())
}

pub fn format_selected_messages_as_text(items: &[&MessageItem]) -> String {
    let mut blocks = Vec::with_capacity(items.len());
    for m in items {
        if m.is_date_separator || m.is_system {
            continue;
        }
        let author = if !m.author_name.is_empty() {
            m.author_name.as_str()
        } else if m.is_outgoing {
            "Вы"
        } else {
            "Собеседник"
        };
        let body = if m.is_deleted {
            "Сообщение удалено".to_string()
        } else if !m.text.is_empty() {
            m.text.clone()
        } else if !m.file_name.is_empty() {
            format!("[Файл: {}]", m.file_name)
        } else {
            String::new()
        };
        if m.time_label.is_empty() {
            blocks.push(format!("{author}:\n{body}"));
        } else {
            blocks.push(format!("{author} ({}):\n{body}", m.time_label));
        }
    }
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_r2_io01_sanitize_file_name_overlong_ext_and_post_truncation_reserved() {
        let exe_hidden = format!("{}.exe.{}", "a".repeat(116), "x".repeat(17));
        let s_exe = sanitize_file_name(&exe_hidden);
        assert!(
            !s_exe.to_ascii_lowercase().ends_with(".exe"),
            "overlong extension must never expose .exe: got {s_exe}"
        );
        assert!(s_exe.ends_with(&format!(".{}", "x".repeat(16))), "got {s_exe}");
        assert!(s_exe.chars().count() <= 100, "len {} > 100", s_exe.chars().count());

        let html_hidden = format!("{}.html.{}", "a".repeat(95), "x".repeat(17));
        let s_html = sanitize_file_name(&html_hidden);
        assert!(
            !s_html.to_ascii_lowercase().ends_with(".html"),
            "overlong extension must never expose .html: got {s_html}"
        );
        assert!(s_html.ends_with(&format!(".{}", "x".repeat(16))), "got {s_html}");
        assert!(s_html.chars().count() <= 100, "len {} > 100", s_html.chars().count());

        let ws_ext = format!("{}.exe{}z", "a".repeat(95), " ".repeat(17));
        let s_ws = sanitize_file_name(&ws_ext);
        assert!(
            !s_ws.to_ascii_lowercase().ends_with(".exe"),
            "space-padded overlong extension must not collapse to .exe: got {s_ws}"
        );
        assert!(s_ws.chars().count() <= 100, "len {} > 100", s_ws.chars().count());

        let con_padded = format!("CON{}x.pdf", " ".repeat(117));
        let s_con = sanitize_file_name(&con_padded);
        assert_ne!(s_con.to_ascii_uppercase(), "CON.PDF");
        assert!(s_con.starts_with("_CON"), "got {s_con}");
        assert!(s_con.ends_with(".pdf"), "got {s_con}");

        let nul_padded = format!("NUL{}x", " ".repeat(120));
        let s_nul = sanitize_file_name(&nul_padded);
        assert_ne!(s_nul.to_ascii_uppercase(), "NUL");
        assert_eq!(s_nul, "_NUL");
    }
}
