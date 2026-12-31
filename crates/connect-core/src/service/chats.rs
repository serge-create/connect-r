use std::collections::HashMap;

use uuid::Uuid;

use crate::error::ConnectError;
use crate::models::{
    extract_raw_message, normalize_birthday_opt, parse_buhphone_message_xml, ChatKind,
    ChatMessage, ChatSummary, MessageReaction, MessageResponseV2, QueryDirection, SessionState,
    SupportLineSummary,
};
use crate::xmpp::{encode_conference_set_options_full, XmppCommand};

use super::{non_empty_opt, strip_legacy_forward_comment, ConnectService};

impl ConnectService {
    pub async fn sync_chats(&self) -> Result<Vec<ChatSummary>, ConnectError> {
        self.with_reauth(|session| async move { self.sync_chats_with_session(&session).await })
            .await
    }

    async fn sync_chats_with_session(
        &self,
        session: &SessionState,
    ) -> Result<Vec<ChatSummary>, ConnectError> {
        let contacts = self
            .api
            .fetch_contacts(&session.rest_url, &session.token)
            .await?;

        let period = self.clients_period_days() as i32;
        let lines_result = self
            .api
            .fetch_support_lines(&session.rest_url, &session.token, period)
            .await;

        let lines_opt = lines_result.ok();
        let session_agent_id = session.agent_id.clone();
        let session_user_display_name = session.user_display_name.clone();
        let session_xmpp_domain = session.xmpp_domain.clone();

        self.with_store_blocking(move |store| {
            let mut agents_with_meta: Vec<(String, String, Option<String>, Option<String>)> =
                Vec::new();
            let mut agents_map: HashMap<String, String> =
                store.load_agents_map().unwrap_or_default();
            if !session_agent_id.is_empty() && !session_user_display_name.is_empty() {
                agents_map.insert(session_agent_id.clone(), session_user_display_name.clone());
            }

            // Pre-index all agents from the fresh payload so last_message_author_name
            // resolves immediately for conferences and support lines on the very first sync.
            for item in &contacts.colleagues {
                let name = item.agent.display_name();
                let avatar = item
                    .agent
                    .avatar_small_url
                    .clone()
                    .or_else(|| item.agent.avatar_url.clone());
                let birthday = normalize_birthday_opt(&item.agent.birthday);
                if !item.agent.id.is_empty() && !name.is_empty() {
                    agents_map.insert(item.agent.id.clone(), name.clone());
                }
                agents_with_meta.push((item.agent.id.clone(), name, avatar, birthday));
            }
            for item in &contacts.business_contacts {
                let name = item.agent.display_name();
                let avatar = item
                    .agent
                    .avatar_small_url
                    .clone()
                    .or_else(|| item.agent.avatar_url.clone());
                let birthday = normalize_birthday_opt(&item.agent.birthday);
                if !item.agent.id.is_empty() && !name.is_empty() {
                    agents_map.insert(item.agent.id.clone(), name.clone());
                }
                agents_with_meta.push((item.agent.id.clone(), name, avatar, birthday));
            }
            if let Some(ref lines) = lines_opt {
                for prov in &lines.provided {
                    for client in &prov.users {
                        let cname = client.agent.display_name();
                        let avatar = client
                            .agent
                            .avatar_small_url
                            .clone()
                            .or_else(|| client.agent.avatar_url.clone());
                        let birthday = normalize_birthday_opt(&client.agent.birthday);
                        if !client.agent.id.is_empty() && !cname.is_empty() {
                            agents_map.insert(client.agent.id.clone(), cname.clone());
                        }
                        agents_with_meta.push((client.agent.id.clone(), cname, avatar, birthday));
                    }
                }
            }

            let mut chats: Vec<ChatSummary> = Vec::new();
            let mut support_lines: Vec<SupportLineSummary> = Vec::new();

            for item in contacts.colleagues {
                let name = item.agent.display_name();
                let lm = extract_last_message_meta(
                    item.last_message.as_ref(),
                    &session_agent_id,
                    &session_user_display_name,
                    &agents_map,
                );
                let birthday = normalize_birthday_opt(&item.agent.birthday);
                chats.push(ChatSummary {
                    chat_key: format!("p2p:{}", item.agent.id),
                    kind: ChatKind::P2P,
                    target_id: item.agent.id,
                    line_id: None,
                    user_id: None,
                    title: name,
                    subtitle: if !item.agent.post.is_empty() {
                        item.agent.post
                    } else {
                        "Коллега".to_string()
                    },
                    avatar_url: item.agent.avatar_small_url.or(item.agent.avatar_url),
                    last_message_id: lm.id,
                    last_message_text: lm.text,
                    last_message_time: lm.time,
                    last_message_author_id: lm.author_id,
                    last_message_author_name: lm.author_name,
                    last_message_is_outgoing: lm.is_outgoing,
                    last_message_read_time: lm.read_time,
                    last_read_message_id: item.last_read_message_id,
                    last_message_type: lm.msg_type,
                    last_message_raw: lm.raw,
                    member_count: None,
                    unread_count: item.unread_count,
                    pinned_position: item.pinned_position,
                    xmpp_domain: non_empty_opt(&item.agent.xmpp_domain),
                    notifications_enabled: true,
                    birthday,
                });
            }

            for item in contacts.business_contacts {
                let name = item.agent.display_name();
                let lm = extract_last_message_meta(
                    item.last_message.as_ref(),
                    &session_agent_id,
                    &session_user_display_name,
                    &agents_map,
                );
                let birthday = normalize_birthday_opt(&item.agent.birthday);
                chats.push(ChatSummary {
                    chat_key: format!("business:{}", item.agent.id),
                    kind: ChatKind::BusinessContact,
                    target_id: item.agent.id,
                    line_id: None,
                    user_id: None,
                    title: name,
                    subtitle: "Деловой контакт".to_string(),
                    avatar_url: item.agent.avatar_small_url.or(item.agent.avatar_url),
                    last_message_id: lm.id,
                    last_message_text: lm.text,
                    last_message_time: lm.time,
                    last_message_author_id: lm.author_id,
                    last_message_author_name: lm.author_name,
                    last_message_is_outgoing: lm.is_outgoing,
                    last_message_read_time: lm.read_time,
                    last_read_message_id: item.last_read_message_id,
                    last_message_type: lm.msg_type,
                    last_message_raw: lm.raw,
                    member_count: None,
                    unread_count: item.unread_count,
                    pinned_position: item.pinned_position,
                    xmpp_domain: non_empty_opt(&item.agent.xmpp_domain),
                    notifications_enabled: true,
                    birthday,
                });
            }

            for conf in contacts.conferences {
                let member_count = conf.active_member_count();
                let lm = extract_last_message_meta(
                    conf.last_message.as_ref(),
                    &session_agent_id,
                    &session_user_display_name,
                    &agents_map,
                );
                chats.push(ChatSummary {
                    chat_key: format!("conf:{}", conf.id),
                    kind: ChatKind::Conference,
                    target_id: conf.id,
                    line_id: None,
                    user_id: None,
                    title: if conf.name.trim().is_empty() {
                        "Конференция".to_string()
                    } else {
                        conf.name
                    },
                    subtitle: "Конференция".to_string(),
                    avatar_url: conf.avatar_small_url.or(conf.avatar_url),
                    last_message_id: lm.id,
                    last_message_text: lm.text,
                    last_message_time: lm.time,
                    last_message_author_id: lm.author_id,
                    last_message_author_name: lm.author_name,
                    last_message_is_outgoing: lm.is_outgoing,
                    last_message_read_time: lm.read_time,
                    last_read_message_id: conf.last_read_message_id,
                    last_message_type: lm.msg_type,
                    last_message_raw: lm.raw,
                    member_count,
                    unread_count: conf.unread_count,
                    pinned_position: conf.pinned_position,
                    xmpp_domain: non_empty_opt(&conf.xmpp_domain),
                    notifications_enabled: conf.notifications_enabled,
                    birthday: None,
                });
            }

            if let Some(lines) = lines_opt {
                for rec in lines.received {
                    let line_name = if rec.line.name.trim().is_empty() {
                        "Линия поддержки".to_string()
                    } else {
                        rec.line.name
                    };
                    let line_avatar = rec.line.avatar_small_url.or(rec.line.avatar_url);
                    if !rec.line.id.trim().is_empty() {
                        support_lines.push(SupportLineSummary {
                            id: rec.line.id.clone(),
                            name: line_name.clone(),
                            avatar_url: line_avatar.clone(),
                            is_provided: false,
                        });
                    }
                    let lm = extract_last_message_meta(
                        rec.last_message.as_ref(),
                        &session_agent_id,
                        &session_user_display_name,
                        &agents_map,
                    );
                    chats.push(ChatSummary {
                        chat_key: format!("line_rec:{}:{}", rec.line.id, session_agent_id),
                        kind: ChatKind::SupportLineReceived,
                        target_id: rec.line.id.clone(),
                        line_id: Some(rec.line.id),
                        user_id: Some(session_agent_id.clone()),
                        title: line_name,
                        subtitle: "Линия поддержки".to_string(),
                        avatar_url: line_avatar,
                        last_message_id: lm.id,
                        last_message_text: lm.text,
                        last_message_time: lm.time,
                        last_message_author_id: lm.author_id,
                        last_message_author_name: lm.author_name,
                        last_message_is_outgoing: lm.is_outgoing,
                        last_message_read_time: lm.read_time,
                        last_read_message_id: rec.last_read_message_id,
                        last_message_type: lm.msg_type,
                        last_message_raw: lm.raw,
                        member_count: None,
                        unread_count: rec.unread_count,
                        pinned_position: rec.pinned_position,
                        xmpp_domain: non_empty_opt(&session_xmpp_domain),
                        notifications_enabled: true,
                        birthday: None,
                    });
                }

                for prov in lines.provided {
                    let line_name = if prov.line.name.trim().is_empty() {
                        "Линия поддержки".to_string()
                    } else {
                        prov.line.name
                    };
                    let line_avatar = prov
                        .line
                        .avatar_small_url
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| prov.line.avatar_url.filter(|s| !s.trim().is_empty()));
                    if !prov.line.id.trim().is_empty() {
                        support_lines.push(SupportLineSummary {
                            id: prov.line.id.clone(),
                            name: line_name.clone(),
                            avatar_url: line_avatar,
                            is_provided: true,
                        });
                    }
                    for client in prov.users {
                        let cname = client.agent.display_name();
                        let birthday = normalize_birthday_opt(&client.agent.birthday);
                        let lm = extract_last_message_meta(
                            client.last_message.as_ref(),
                            &session_agent_id,
                            &session_user_display_name,
                            &agents_map,
                        );
                        chats.push(ChatSummary {
                            chat_key: format!("line_prov:{}:{}", prov.line.id, client.agent.id),
                            kind: ChatKind::SupportLineProvided,
                            target_id: client.agent.id.clone(),
                            line_id: Some(prov.line.id.clone()),
                            user_id: Some(client.agent.id),
                            title: cname,
                            subtitle: format!("Линия: {line_name}"),
                            avatar_url: client.agent.avatar_small_url.or(client.agent.avatar_url),
                            last_message_id: lm.id,
                            last_message_text: lm.text,
                            last_message_time: lm.time,
                            last_message_author_id: lm.author_id,
                            last_message_author_name: lm.author_name,
                            last_message_is_outgoing: lm.is_outgoing,
                            last_message_read_time: lm.read_time,
                            last_read_message_id: client.last_read_message_id,
                            last_message_type: lm.msg_type,
                            last_message_raw: lm.raw,
                            member_count: None,
                            unread_count: client.unread_count,
                            pinned_position: client.pinned_position,
                            xmpp_domain: non_empty_opt(&client.agent.xmpp_domain),
                            notifications_enabled: true,
                            birthday,
                        });
                    }
                }
            }

            store.upsert_agents_with_meta(&agents_with_meta)?;
            store.upsert_support_lines(&support_lines)?;
            store.upsert_chats(&chats)?;
            store.load_chats()
        })
        .await
    }

    /// Toggles per-conference notifications via `PATCH v2/conference/?id=<id>`,
    /// persists the new state in SQLite, and broadcasts XMPP `conference/set_options`
    /// when XMPP is connected so other logged-in devices sync immediately.
    pub async fn set_conference_notifications(
        &self,
        conference_id_or_key: &str,
        enabled: bool,
    ) -> Result<bool, ConnectError> {
        let trimmed = conference_id_or_key.trim();
        let conf_id = trimmed.strip_prefix("conf:").unwrap_or(trimmed).to_string();
        if conf_id.is_empty() {
            return Err(ConnectError::InvalidServerUrl(
                "пустой идентификатор конференции".to_string(),
            ));
        }
        let conf_id_c = conf_id.clone();
        let opts = self
            .with_reauth(|session| {
                let id_req = conf_id_c.clone();
                async move {
                    self.api
                        .patch_conference_notifications(
                            &session.rest_url,
                            &session.token,
                            &id_req,
                            enabled,
                        )
                        .await
                }
            })
            .await?;
        let effective = opts.notifications_enabled;

        let chat_key = format!("conf:{conf_id}");
        let chat_key_c = chat_key.clone();
        let chat_xmpp_domain = self
            .with_store_blocking(move |store| {
                store.update_chat_notifications_enabled(&chat_key_c, effective)?;
                let domain = store
                    .load_chats()?
                    .into_iter()
                    .find(|c| c.chat_key == chat_key_c)
                    .and_then(|c| c.xmpp_domain);
                Ok(domain)
            })
            .await?;

        if let Ok(Some(session)) = self.load_saved_session() {
            let domain = chat_xmpp_domain
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(session.xmpp_domain.trim());
            if !domain.is_empty() && !session.agent_id.trim().is_empty() {
                let conf_jid = format!("{conf_id}@conference.{domain}");
                let stanza_id = Uuid::new_v4().to_string();
                let xml = encode_conference_set_options_full(
                    &conf_jid,
                    &stanza_id,
                    &session.agent_id,
                    &conf_id,
                    &opts,
                );
                let _ = self.send_xmpp_command(XmppCommand::SendStanza {
                    xml,
                    stanza_id: Some(stanza_id),
                    ack_tx: None,
                });
            }
        }
        Ok(effective)
    }

    pub async fn sync_chat_history(
        &self,
        chat: &ChatSummary,
        date_start: Option<&str>,
        dir: QueryDirection,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        self.with_reauth(|session| async move {
            self.sync_chat_history_with_session(&session, chat, date_start, dir, limit)
                .await
        })
        .await
    }

    async fn sync_chat_history_with_session(
        &self,
        session: &SessionState,
        chat: &ChatSummary,
        date_start: Option<&str>,
        dir: QueryDirection,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let raw_messages = self
            .api
            .fetch_chat_history(&session.rest_url, &session.token, chat, date_start, dir, limit)
            .await?;

        let chat_key = chat.chat_key.clone();
        let agent_id = session.agent_id.clone();
        let user_display_name = session.user_display_name.clone();
        self.with_store_blocking(move |store| {
            let agents_map = store.load_agents_map()?;
            let agent_avatars = store.load_agent_avatars_map()?;
            let mapped: Vec<ChatMessage> = raw_messages
                .into_iter()
                .map(|m| {
                    map_message(
                        &chat_key,
                        &agent_id,
                        &user_display_name,
                        &agents_map,
                        &agent_avatars,
                        m,
                    )
                })
                .collect();
            if !mapped.is_empty() {
                store.upsert_messages(&mapped)?;
                if let Some(last) = mapped.last() {
                    store.update_chat_last_message_from(&chat_key, last, &last.text, true)?;
                }
            }
            store.load_messages(&chat_key)
        })
        .await
    }

}

#[derive(Default)]
struct LastMessageMeta {
    id: Option<String>,
    text: String,
    time: Option<String>,
    author_id: Option<String>,
    author_name: Option<String>,
    is_outgoing: bool,
    read_time: Option<String>,
    msg_type: Option<i32>,
    raw: Option<String>,
}

fn extract_last_message_meta(
    msg: Option<&MessageResponseV2>,
    current_agent_id: &str,
    current_user_name: &str,
    agents_map: &HashMap<String, String>,
) -> LastMessageMeta {
    let Some(m) = msg else {
        return LastMessageMeta::default();
    };
    let is_outgoing = !current_agent_id.is_empty() && m.author_id == current_agent_id;
    let author_id = (!m.author_id.trim().is_empty()).then(|| m.author_id.clone());
    let author_name = if is_outgoing {
        (!current_user_name.trim().is_empty()).then(|| current_user_name.to_string())
    } else if let Some(ref aid) = author_id {
        agents_map.get(aid).cloned()
    } else {
        None
    };
    let read_time = m
        .read_time
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    LastMessageMeta {
        id: (!m.id.is_empty()).then(|| m.id.clone()),
        text: m.preview_text(),
        time: (!m.time.is_empty()).then(|| m.time.clone()),
        author_id,
        author_name,
        is_outgoing,
        read_time,
        msg_type: Some(m.r#type),
        raw: extract_raw_message(m.r#type, &m.message, m.is_deleted()),
    }
}

pub(super) fn map_message(
    chat_key: &str,
    current_agent_id: &str,
    current_user_name: &str,
    agents_map: &HashMap<String, String>,
    agent_avatars: &HashMap<String, String>,
    raw: MessageResponseV2,
) -> ChatMessage {
    let is_outgoing = !current_agent_id.is_empty() && raw.author_id == current_agent_id;
    let author_name = if is_outgoing {
        current_user_name.to_string()
    } else {
        agents_map
            .get(&raw.author_id)
            .cloned()
            .unwrap_or_else(|| {
                if raw.author_id.is_empty() {
                    "Система".to_string()
                } else {
                    raw.author_id.chars().take(8).collect()
                }
            })
    };
    let author_avatar_url = agent_avatars.get(&raw.author_id).cloned();

    let is_deleted = raw.is_deleted();
    if is_deleted {
        return ChatMessage {
            id: raw.id,
            chat_key: chat_key.to_string(),
            author_id: raw.author_id,
            author_name,
            author_avatar_url,
            text: String::new(),
            raw_message: None,
            time: raw.time,
            read_time: raw.read_time,
            state: "D".to_string(),
            msg_type: raw.r#type,
            is_outgoing,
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
    }

    let raw_message = extract_raw_message(raw.r#type, &raw.message, false);

    let (file_id, mut file_name, file_url, mut file_size, preview_url, audio_duration) =
        match raw.file_info.as_ref() {
            Some(info) => (
                info.best_file_id(),
                info.name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                info.best_url(),
                info.size.filter(|s| *s > 0),
                info.best_preview_url(),
                info.audio_message
                    .as_ref()
                    .map(|a| a.duration)
                    .filter(|d| *d > 0),
            ),
            None => (None, None, None, None, None, None),
        };
    let parsed_xml = parse_buhphone_message_xml(&raw.message);
    if let Some(ref xml) = parsed_xml {
        if file_name.is_none() {
            file_name = xml.filename.clone();
        }
        if file_size.is_none() {
            file_size = xml.filesize;
        }
    }
    let is_edited = raw.state.eq_ignore_ascii_case("E")
        || raw
            .update_time
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
    let is_pinned = raw.pinned.is_some();
    let (reply_to_id, reply_preview, forward_from) = match raw.linked_message.as_ref() {
        Some(linked) if linked.action.eq_ignore_ascii_case("reply") => (
            if linked.message.id.is_empty() {
                None
            } else {
                Some(linked.message.id.clone())
            },
            Some(linked.message.preview_text()),
            None,
        ),
        Some(linked) if linked.action.eq_ignore_ascii_case("forward") => {
            let author = agents_map
                .get(&linked.message.author_id)
                .cloned()
                .unwrap_or_else(|| {
                    if linked.message.author_id.is_empty() {
                        "Пересланное сообщение".to_string()
                    } else {
                        linked.message.author_id.chars().take(8).collect()
                    }
                });
            let orig = if linked.message.is_deleted() {
                "Сообщение удалено".to_string()
            } else {
                linked.message.preview_text()
            };
            let orig_opt = if orig.trim().is_empty() {
                None
            } else {
                Some(orig)
            };
            (None, orig_opt, Some(author))
        }
        _ => (None, None, None),
    };
    let mut reactions: Vec<MessageReaction> = raw
        .reactions
        .as_ref()
        .map(|map| {
            map.iter()
                .filter(|(_, info)| !info.value.trim().is_empty())
                .map(|(uid, info)| MessageReaction {
                    user_id: uid.clone(),
                    value: info.value.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    reactions.sort_by(|a, b| a.user_id.cmp(&b.user_id));
    let has_file = file_id.is_some()
        || file_name.is_some()
        || file_url.is_some()
        || raw.r#type == 70;
    let preview = if let Some(xml) = parsed_xml {
        if has_file {
            xml.comment.unwrap_or_default()
        } else {
            xml.body
                .or(xml.comment)
                .unwrap_or_else(|| "[Системное сообщение]".to_string())
        }
    } else {
        let raw_preview = raw.preview_text();
        if forward_from.is_some() {
            strip_legacy_forward_comment(&raw_preview)
        } else {
            raw_preview
        }
    };

    ChatMessage {
        id: raw.id.clone(),
        chat_key: chat_key.to_string(),
        author_id: raw.author_id.clone(),
        author_name,
        author_avatar_url,
        text: preview,
        raw_message,
        time: raw.time,
        read_time: raw.read_time,
        state: if raw.state.is_empty() {
            "delivered".to_string()
        } else {
            raw.state
        },
        msg_type: raw.r#type,
        is_outgoing,
        file_id,
        file_name,
        file_url,
        file_size,
        local_path: None,
        is_edited,
        is_pinned,
        reply_to_id,
        reply_preview,
        forward_from,
        reactions,
        preview_url,
        audio_duration,
    }
}

// ============================================================================
// Tickets (Service Desk) methods on ConnectService
// ============================================================================

