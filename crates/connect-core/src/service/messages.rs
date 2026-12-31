use std::time::Duration;

use chrono::Utc;
use tokio::sync::oneshot;
use tracing::warn;
use uuid::Uuid;

use crate::error::ConnectError;
use crate::models::{
    ChatKind, ChatMessage, ChatSummary, MessageForward, MessageReply, SendMessageOptions,
    SessionState,
};
use crate::xmpp::{
    encode_pin_message, encode_presence_with_auto, encode_reaction_add, encode_reaction_remove,
    encode_replica_conference_edit, encode_replica_conference_remove, encode_replica_line_edit,
    encode_replica_line_remove, encode_replica_p2p_edit, encode_replica_p2p_remove,
    encode_unpin_message, XmppCommand,
};
use crate::APP_VERSION;

use super::chats::map_message;
use super::ConnectService;

const XMPP_P2P_ECHO_TIMEOUT: Duration = Duration::from_secs(5);
const XMPP_STANZA_ACK_TIMEOUT: Duration = Duration::from_secs(5);

impl ConnectService {
    pub async fn send_message(
        &self,
        chat: &ChatSummary,
        text: &str,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        self.send_message_with_options(chat, text, SendMessageOptions::default())
            .await
    }

    pub async fn send_message_with_options(
        &self,
        chat: &ChatSummary,
        text: &str,
        options: SendMessageOptions,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let trimmed = text.trim();
        if trimmed.is_empty() && options.forward.is_none() {
            return self.load_cached_messages(&chat.chat_key);
        }

        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let msg_id = Uuid::new_v4().to_string();
        let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();

        let reply_rest = options.reply_to_id.as_deref().map(|to| MessageReply {
            to: to.to_string(),
            coord: String::new(),
        });
        let forward_rest = options.forward.as_ref().map(|f| MessageForward {
            from_type: f.from_type.clone(),
            from_id: f.from_id.clone(),
            message_id: f.message_id.clone(),
        });
        let forward_label = options.forward.as_ref().map(|f| f.label.clone());
        let (wire_text, local_text, local_reply_preview, last_msg_preview) = match options.forward.as_ref() {
            Some(fwd) => {
                let wire = format_legacy_forward_text(
                    &fwd.label,
                    &fwd.original_time,
                    &fwd.original_text,
                    trimmed,
                );
                let orig_clean = strip_legacy_forward_comment(&fwd.original_text);
                let orig_for_preview = if !orig_clean.is_empty() {
                    orig_clean
                } else {
                    extract_legacy_forward_body(&fwd.original_text)
                        .unwrap_or_else(|| fwd.original_text.trim().to_string())
                };
                let preview = if !orig_for_preview.is_empty() {
                    Some(orig_for_preview.clone())
                } else {
                    options.reply_preview.clone()
                };
                let chat_preview = if !trimmed.is_empty() {
                    trimmed.to_string()
                } else if !orig_for_preview.is_empty() {
                    orig_for_preview
                } else {
                    "[Пересланное сообщение]".to_string()
                };
                (wire, trimmed.to_string(), preview, chat_preview)
            }
            None => (
                trimmed.to_string(),
                trimmed.to_string(),
                options.reply_preview.clone(),
                trimmed.to_string(),
            ),
        };

        let mut optimistic = ChatMessage {
            id: msg_id.clone(),
            chat_key: chat.chat_key.clone(),
            author_id: session.agent_id.clone(),
            author_name: session.user_display_name.clone(),
            author_avatar_url: None,
            text: local_text,
            raw_message: None,
            time: now_iso.clone(),
            read_time: None,
            state: "sending".to_string(),
            msg_type: 1,
            is_outgoing: true,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id: options.reply_to_id.clone(),
            reply_preview: local_reply_preview,
            forward_from: forward_label,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };

        {
            let mut opt_c = optimistic.clone();
            let ck = chat.chat_key.clone();
            let preview_c = last_msg_preview.clone();
            let own_id = session.agent_id.clone();
            optimistic.author_avatar_url = self
                .with_store_blocking(move |store| {
                    let avatar = store
                        .load_agent_avatars_map()
                        .ok()
                        .and_then(|m| m.get(&own_id).cloned());
                    opt_c.author_avatar_url = avatar.clone();
                    store.upsert_messages(std::slice::from_ref(&opt_c))?;
                    store.update_chat_last_message_from(&ck, &opt_c, &preview_c, false)?;
                    Ok(avatar)
                })
                .await?;
        }

        // For P2P / BusinessContact chats, try XMPP first awaiting `p2pchatecho`,
        // falling back seamlessly to REST if XMPP is offline, errors, or times out.
        if matches!(chat.kind, ChatKind::P2P | ChatKind::BusinessContact) {
            if let Some((to_jid, false, recipient_id)) = target_xmpp_jid(chat, &session) {
                let (ack_tx, ack_rx) = oneshot::channel();
                let fwd_tuple = options
                    .forward
                    .as_ref()
                    .map(|f| (f.from_id.clone(), f.from_type.clone(), f.message_id.clone()));
                if self
                    .send_xmpp_command(XmppCommand::SendP2PMessage {
                        to_jid,
                        message_id: msg_id.clone(),
                        author_id: session.agent_id.clone(),
                        recipient_id,
                        text: wire_text.clone(),
                        reply_to: options.reply_to_id.clone(),
                        forward: fwd_tuple,
                        ack_tx,
                    })
                    .is_ok()
                {
                    if let Ok(Ok(Ok(server_ts))) =
                        tokio::time::timeout(XMPP_P2P_ECHO_TIMEOUT, ack_rx).await
                    {
                        optimistic.state = "delivered".to_string();
                        if let Some(ts) = server_ts {
                            optimistic.time = ts;
                        }
                        let ck = chat.chat_key.clone();
                        return self
                            .with_store_blocking(move |store| {
                                store.upsert_messages(&[optimistic])?;
                                store.load_messages(&ck)
                            })
                            .await;
                    }
                    warn!("XMPP P2P send did not receive echo in time; falling back to REST");
                }
            }
        }

        let send_res = self
            .with_reauth_for(&session, |sess| {
                let reply_rest = reply_rest.clone();
                let forward_rest = forward_rest.clone();
                let msg_id = &msg_id;
                let wire_text = &wire_text;
                async move {
                    self.api
                        .send_text_message_with_options(
                            &sess.rest_url,
                            &sess.token,
                            chat,
                            msg_id,
                            wire_text,
                            reply_rest,
                            forward_rest,
                        )
                        .await
                }
            })
            .await;

        match send_res {
            Ok(()) => {
                optimistic.state = "sent".to_string();
                let ck = chat.chat_key.clone();
                self.with_store_blocking(move |store| {
                    store.upsert_messages(&[optimistic])?;
                    store.load_messages(&ck)
                })
                .await
            }
            Err(e) => {
                optimistic.state = "failed".to_string();
                let _ = self
                    .with_store_blocking(move |store| store.upsert_messages(&[optimistic]))
                    .await;
                Err(e)
            }
        }
    }

    pub async fn edit_message(
        &self,
        chat: &ChatSummary,
        message_id: &str,
        new_text: &str,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let trimmed = new_text.trim();
        if trimmed.is_empty() {
            return self.load_cached_messages(&chat.chat_key);
        }
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let Some((to_jid, _is_group, _)) = target_xmpp_jid(chat, &session) else {
            return Err(ConnectError::Network("Неизвестный XMPP-адрес чата".to_string()));
        };
        let stanza_id = Uuid::new_v4().to_string();
        let xml = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => encode_replica_p2p_edit(
                &to_jid,
                &stanza_id,
                message_id,
                &session.agent_id,
                &chat.target_id,
                trimmed,
            ),
            ChatKind::Conference => encode_replica_conference_edit(
                &to_jid,
                &stanza_id,
                message_id,
                &session.agent_id,
                &chat.target_id,
                trimmed,
            ),
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let line_id = chat.line_id.as_deref().unwrap_or(&chat.target_id);
                let user_id = chat.user_id.as_deref().unwrap_or(&session.agent_id);
                encode_replica_line_edit(
                    &to_jid,
                    &stanza_id,
                    message_id,
                    &session.agent_id,
                    user_id,
                    line_id,
                    trimmed,
                )
            }
        };
        self.send_xmpp_stanza_with_ack(xml, Some(stanza_id)).await?;
        let ck = chat.chat_key.clone();
        let mid = message_id.to_string();
        let new_txt = trimmed.to_string();
        self.with_store_blocking(move |store| {
            store.update_message_text(&ck, &mid, &new_txt)?;
            store.load_messages(&ck)
        })
        .await
    }

    pub async fn delete_message(
        &self,
        chat: &ChatSummary,
        message_id: &str,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let Some((to_jid, _is_group, _)) = target_xmpp_jid(chat, &session) else {
            return Err(ConnectError::Network("Неизвестный XMPP-адрес чата".to_string()));
        };
        let stanza_id = Uuid::new_v4().to_string();
        let xml = match chat.kind {
            ChatKind::P2P | ChatKind::BusinessContact => encode_replica_p2p_remove(
                &to_jid,
                &stanza_id,
                message_id,
                &session.agent_id,
                &chat.target_id,
            ),
            ChatKind::Conference => encode_replica_conference_remove(
                &to_jid,
                &stanza_id,
                message_id,
                &session.agent_id,
                &chat.target_id,
            ),
            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
                let line_id = chat.line_id.as_deref().unwrap_or(&chat.target_id);
                let user_id = chat.user_id.as_deref().unwrap_or(&session.agent_id);
                encode_replica_line_remove(
                    &to_jid,
                    &stanza_id,
                    message_id,
                    &session.agent_id,
                    user_id,
                    line_id,
                )
            }
        };
        self.send_xmpp_stanza_with_ack(xml, Some(stanza_id)).await?;
        let ck = chat.chat_key.clone();
        let mid = message_id.to_string();
        self.with_store_blocking(move |store| {
            store.delete_message(&ck, &mid)?;
            store.load_messages(&ck)
        })
        .await
    }

    pub async fn set_message_pinned(
        &self,
        chat: &ChatSummary,
        message_id: &str,
        pinned: bool,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let Some((to_jid, is_group, protocol_chat_id)) = target_xmpp_jid(chat, &session) else {
            return Err(ConnectError::Network("Неизвестный XMPP-адрес чата".to_string()));
        };
        let stanza_id = Uuid::new_v4().to_string();
        let chat_type = chat.xmpp_chat_type();
        let xml = if pinned {
            encode_pin_message(
                &to_jid,
                is_group,
                &stanza_id,
                message_id,
                &session.agent_id,
                chat_type,
                &protocol_chat_id,
                None,
            )
        } else {
            encode_unpin_message(
                &to_jid,
                is_group,
                &stanza_id,
                message_id,
                &session.agent_id,
                chat_type,
                &protocol_chat_id,
            )
        };
        self.send_xmpp_command(XmppCommand::SendStanza {
            xml,
            stanza_id: Some(stanza_id),
            ack_tx: None,
        })?;
        let ck = chat.chat_key.clone();
        let mid = message_id.to_string();
        self.with_store_blocking(move |store| {
            store.set_message_pinned(&ck, &mid, pinned)?;
            store.load_messages(&ck)
        })
        .await
    }

    pub async fn toggle_reaction(
        &self,
        chat: &ChatSummary,
        message_id: &str,
        emoji: &str,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let Some((to_jid, is_group, protocol_chat_id)) = target_xmpp_jid(chat, &session) else {
            return Err(ConnectError::Network("Неизвестный XMPP-адрес чата".to_string()));
        };
        let already_same = {
            let ck = chat.chat_key.clone();
            let mid = message_id.to_string();
            let uid = session.agent_id.clone();
            let emo = emoji.to_string();
            self.with_store_blocking(move |store| {
                Ok(store
                    .find_message_by_id(&ck, &mid)?
                    .map(|m| {
                        m.reactions
                            .iter()
                            .any(|r| r.user_id == uid && r.value == emo)
                    })
                    .unwrap_or(false))
            })
            .await?
        };
        let stanza_id = Uuid::new_v4().to_string();
        let chat_type = chat.xmpp_chat_type();
        let xml = if already_same {
            encode_reaction_remove(
                &to_jid,
                is_group,
                &stanza_id,
                message_id,
                &session.agent_id,
                chat_type,
                &protocol_chat_id,
            )
        } else {
            encode_reaction_add(
                &to_jid,
                is_group,
                &stanza_id,
                message_id,
                &session.agent_id,
                chat_type,
                &protocol_chat_id,
                emoji,
            )
        };
        self.send_xmpp_command(XmppCommand::SendStanza {
            xml,
            stanza_id: Some(stanza_id),
            ack_tx: None,
        })?;
        let ck = chat.chat_key.clone();
        let mid = message_id.to_string();
        let uid = session.agent_id.clone();
        let val = if already_same {
            None
        } else {
            Some(emoji.to_string())
        };
        self.with_store_blocking(move |store| {
            store.apply_message_reaction(&ck, &mid, &uid, val.as_deref())?;
            store.load_messages(&ck)
        })
        .await
    }

    pub fn set_own_presence(&self, status: i32) -> Result<(), ConnectError> {
        self.set_own_presence_with_auto(status, false)
    }

    pub fn set_own_presence_with_auto(
        &self,
        status: i32,
        is_auto: bool,
    ) -> Result<(), ConnectError> {
        let stanza_id = Uuid::new_v4().to_string();
        let xml = encode_presence_with_auto(&stanza_id, status, APP_VERSION, is_auto);
        self.send_xmpp_command(XmppCommand::SendStanza {
            xml,
            stanza_id: Some(stanza_id),
            ack_tx: None,
        })
    }

    pub async fn sync_pinned_messages(
        &self,
        chat: &ChatSummary,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let raw = self
            .with_reauth_for(&session, |sess| async move {
                self.api
                    .fetch_pinned_messages(&sess.rest_url, &sess.token, chat, 20)
                    .await
            })
            .await?;
        let ck = chat.chat_key.clone();
        let agent_id = session.agent_id.clone();
        let user_display_name = session.user_display_name.clone();
        self.with_store_blocking(move |store| {
            let agents_map = store.load_agents_map()?;
            let agent_avatars = store.load_agent_avatars_map()?;
            let mapped: Vec<ChatMessage> = raw
                .into_iter()
                .map(|m| {
                    let mut cm = map_message(
                        &ck,
                        &agent_id,
                        &user_display_name,
                        &agents_map,
                        &agent_avatars,
                        m,
                    );
                    cm.is_pinned = true;
                    cm
                })
                .collect();
            if !mapped.is_empty() {
                store.upsert_messages(&mapped)?;
            }
            store.load_pinned_messages(&ck)
        })
        .await
    }

    pub(super) async fn send_xmpp_stanza_with_ack(
        &self,
        xml: String,
        stanza_id: Option<String>,
    ) -> Result<(), ConnectError> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.send_xmpp_command(XmppCommand::SendStanza {
            xml,
            stanza_id,
            ack_tx: Some(ack_tx),
        })?;
        match tokio::time::timeout(XMPP_STANZA_ACK_TIMEOUT, ack_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(ConnectError::Network("Канал подтверждения XMPP закрыт".to_string())),
            Err(_) => {
                // Server may not echo stanza id on groupchat/edit; treat timeout as optimistic success only?
                // Wait: return timeout error so UI informs user honestly.
                Err(ConnectError::Network("Истекло время ожидания ответа XMPP".to_string()))
            }
        }
    }

    pub async fn mark_as_read(
        &self,
        chat: &ChatSummary,
        message_id: &str,
    ) -> Result<(), ConnectError> {
        self.with_reauth(|sess| async move {
            self.api
                .mark_chat_as_read(&sess.rest_url, &sess.token, chat, message_id)
                .await
        })
        .await?;
        let ck = chat.chat_key.clone();
        let mid = message_id.to_string();
        self.with_store_blocking(move |store| store.reset_chat_unread_with_last_read(&ck, &mid))
            .await
    }

}

const LEGACY_FORWARD_SEP: &str = "====================";

/// Strips the original 1C-Connect legacy forward quote block (`====...====`)
/// and returns only the trailing comment (empty if there was no comment).
pub fn strip_legacy_forward_comment(raw_text: &str) -> String {
    if raw_text.contains(LEGACY_FORWARD_SEP) {
        raw_text
            .rsplit(LEGACY_FORWARD_SEP)
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    } else {
        raw_text.trim().to_string()
    }
}

/// Extracts the quoted message body from a legacy forward block (`====...====`),
/// dropping the `Переслано от ...` header line.
pub fn extract_legacy_forward_body(raw_text: &str) -> Option<String> {
    let start = raw_text.find(LEGACY_FORWARD_SEP)?;
    let end = raw_text.rfind(LEGACY_FORWARD_SEP)?;
    if end <= start {
        return None;
    }
    let inside = raw_text[start + LEGACY_FORWARD_SEP.len()..end].trim();
    if inside.is_empty() {
        return None;
    }
    let mut lines = inside.lines();
    let first = lines.next().unwrap_or("").trim();
    let rest: String = lines.collect::<Vec<_>>().join("\n").trim().to_string();
    let is_header = first.starts_with("Переслано от")
        || first.starts_with("Переслано из")
        || first.starts_with("Forwarded from");
    if is_header {
        if rest.is_empty() {
            None
        } else {
            Some(rest)
        }
    } else {
        Some(inside.to_string())
    }
}

/// Formats a forwarded message body using the exact `====================`
/// legacy quote wrapper expected by 1C-Connect Desktop 5.5.6 (`QuoteForwardUtils`).
pub fn format_legacy_forward_text(
    author: &str,
    time_iso: &str,
    original_text: &str,
    comment: &str,
) -> String {
    let clean_original = if original_text.contains(LEGACY_FORWARD_SEP) {
        extract_legacy_forward_body(original_text)
            .unwrap_or_else(|| strip_legacy_forward_comment(original_text))
    } else {
        original_text.trim().to_string()
    };
    let date_part = chrono::DateTime::parse_from_rfc3339(time_iso.trim())
        .map(|dt| {
            format!(
                " [{}]",
                dt.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M")
            )
        })
        .unwrap_or_default();
    let header_author = if author.trim().is_empty() {
        "Пересланное сообщение"
    } else {
        author.trim()
    };
    let mut out = format!(
        "{LEGACY_FORWARD_SEP}\nПереслано от {header_author}{date_part}\n{clean_original}\n{LEGACY_FORWARD_SEP}"
    );
    let trimmed_comment = comment.trim();
    if !trimmed_comment.is_empty() {
        out.push('\n');
        out.push_str(trimmed_comment);
    }
    out
}

pub fn target_xmpp_jid(chat: &ChatSummary, session: &SessionState) -> Option<(String, bool, String)> {
    let fallback_domain = session.xmpp_domain.trim();
    let chat_domain = chat
        .xmpp_domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_domain);
    match chat.kind {
        ChatKind::P2P | ChatKind::BusinessContact => {
            if chat.target_id.is_empty() || chat_domain.is_empty() {
                return None;
            }
            Some((
                format!("{}@{chat_domain}", chat.target_id),
                false,
                chat.target_id.clone(),
            ))
        }
        ChatKind::Conference => {
            if chat.target_id.is_empty() || chat_domain.is_empty() {
                return None;
            }
            Some((
                format!("{}@conference.{chat_domain}", chat.target_id),
                true,
                chat.target_id.clone(),
            ))
        }
        ChatKind::SupportLineReceived => {
            let line_id = chat.line_id.as_deref().unwrap_or(&chat.target_id);
            if line_id.is_empty() || session.agent_id.is_empty() || fallback_domain.is_empty() {
                return None;
            }
            let sub_id = format!("{}-{line_id}", session.agent_id);
            Some((format!("{sub_id}@conference.{fallback_domain}"), true, sub_id))
        }
        ChatKind::SupportLineProvided => {
            let line_id = chat.line_id.as_deref().unwrap_or("");
            let user_id = chat.user_id.as_deref().unwrap_or(&chat.target_id);
            if line_id.is_empty() || user_id.is_empty() || chat_domain.is_empty() {
                return None;
            }
            let sub_id = format!("{user_id}-{line_id}");
            Some((format!("{sub_id}@conference.{chat_domain}"), true, sub_id))
        }
    }
}

