use rusqlite::{params, OptionalExtension};

use crate::error::ConnectError;
use crate::models::{sanitize_buhphone_preview, ChatKind, ChatMessage, ChatSummary};

use super::LocalStore;

impl LocalStore {
    pub fn upsert_chats(&mut self, chats: &[ChatSummary]) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO chats (
                        chat_key, kind, target_id, line_id, user_id, title, subtitle,
                        avatar_url, last_message_id, last_message_text, last_message_time,
                        last_message_author_id, last_message_author_name,
                        last_message_is_outgoing, last_message_read_time,
                        last_read_message_id, last_message_type, last_message_raw,
                        member_count, unread_count, pinned_position, xmpp_domain,
                        notifications_enabled, birthday
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                        ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22,
                        ?23, ?24
                     )
                     ON CONFLICT(chat_key) DO UPDATE SET
                        kind = excluded.kind,
                        target_id = excluded.target_id,
                        line_id = excluded.line_id,
                        user_id = excluded.user_id,
                        title = excluded.title,
                        subtitle = excluded.subtitle,
                        avatar_url = excluded.avatar_url,
                        last_message_id = excluded.last_message_id,
                        last_message_text = excluded.last_message_text,
                        last_message_time = excluded.last_message_time,
                        last_message_author_id = excluded.last_message_author_id,
                        last_message_author_name = excluded.last_message_author_name,
                        last_message_is_outgoing = excluded.last_message_is_outgoing,
                        last_message_read_time = excluded.last_message_read_time,
                        last_read_message_id = COALESCE(excluded.last_read_message_id, chats.last_read_message_id),
                        last_message_type = excluded.last_message_type,
                        last_message_raw = excluded.last_message_raw,
                        member_count = COALESCE(excluded.member_count, chats.member_count),
                        unread_count = excluded.unread_count,
                        pinned_position = excluded.pinned_position,
                        xmpp_domain = COALESCE(excluded.xmpp_domain, chats.xmpp_domain),
                        notifications_enabled = excluded.notifications_enabled,
                        birthday = excluded.birthday",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;

            for chat in chats {
                stmt.execute(params![
                    chat.chat_key,
                    chat.kind.as_str(),
                    chat.target_id,
                    chat.line_id,
                    chat.user_id,
                    chat.title,
                    chat.subtitle,
                    chat.avatar_url,
                    chat.last_message_id,
                    chat.last_message_text,
                    chat.last_message_time,
                    chat.last_message_author_id,
                    chat.last_message_author_name,
                    if chat.last_message_is_outgoing { 1i32 } else { 0i32 },
                    chat.last_message_read_time,
                    chat.last_read_message_id,
                    chat.last_message_type,
                    chat.last_message_raw,
                    chat.member_count.map(|c| c as i64),
                    chat.unread_count,
                    chat.pinned_position,
                    chat.xmpp_domain,
                    if chat.notifications_enabled { 1i32 } else { 0i32 },
                    chat.birthday,
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn load_chats(&self) -> Result<Vec<ChatSummary>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT chat_key, kind, target_id, line_id, user_id, title, subtitle,
                        avatar_url, last_message_id, last_message_text, last_message_time,
                        last_message_author_id, last_message_author_name,
                        last_message_is_outgoing, last_message_read_time,
                        last_read_message_id, last_message_type, last_message_raw,
                        member_count, unread_count, pinned_position, xmpp_domain,
                        notifications_enabled, birthday
                 FROM chats
                 ORDER BY
                    CASE WHEN pinned_position IS NULL THEN 1 ELSE 0 END ASC,
                    pinned_position ASC,
                    COALESCE(last_message_time, '') DESC,
                    title ASC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                let member_count_raw: Option<i64> = row.get(18)?;
                Ok(ChatSummary {
                    chat_key: row.get(0)?,
                    kind: ChatKind::from_str(&row.get::<_, String>(1)?),
                    target_id: row.get(2)?,
                    line_id: row.get(3)?,
                    user_id: row.get(4)?,
                    title: row.get(5)?,
                    subtitle: row.get(6)?,
                    avatar_url: row.get(7)?,
                    last_message_id: row.get(8)?,
                    last_message_text: row.get(9)?,
                    last_message_time: row.get(10)?,
                    last_message_author_id: row.get(11)?,
                    last_message_author_name: row.get(12)?,
                    last_message_is_outgoing: row.get::<_, i32>(13)? != 0,
                    last_message_read_time: row.get(14)?,
                    last_read_message_id: row.get(15)?,
                    last_message_type: row.get(16)?,
                    last_message_raw: row.get(17)?,
                    member_count: member_count_raw.and_then(|v| u32::try_from(v).ok()),
                    unread_count: row.get(19)?,
                    pinned_position: row.get(20)?,
                    xmpp_domain: row.get(21)?,
                    notifications_enabled: row.get::<_, i32>(22)? != 0,
                    birthday: row.get(23)?,
                })
            })
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            let mut chat = row.map_err(|e| ConnectError::Storage(e.to_string()))?;
            if chat.last_message_text.contains("<buhphone")
                && chat.last_message_text.contains("</buhphone>")
            {
                if chat.last_message_raw.is_none() {
                    chat.last_message_raw = Some(chat.last_message_text.clone());
                }
                chat.last_message_text = sanitize_buhphone_preview(&chat.last_message_text, None);
            }
            out.push(chat);
        }
        Ok(out)
    }

    pub fn reset_chat_unread(&self, chat_key: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats SET unread_count = 0 WHERE chat_key = ?1",
                params![chat_key],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_chat_notifications_enabled(
        &self,
        chat_key: &str,
        enabled: bool,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats SET notifications_enabled = ?2 WHERE chat_key = ?1",
                params![chat_key, if enabled { 1i32 } else { 0i32 }],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn reset_chat_unread_with_last_read(
        &self,
        chat_key: &str,
        message_id: &str,
    ) -> Result<(), ConnectError> {
        let mid = (!message_id.trim().is_empty()).then_some(message_id);
        self.conn
            .execute(
                "UPDATE chats
                 SET unread_count = 0,
                     last_read_message_id = COALESCE(?2, last_read_message_id)
                 WHERE chat_key = ?1",
                params![chat_key, mid],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }


    pub fn update_chat_last_message(
        &self,
        chat_key: &str,
        message_id: &str,
        text: &str,
        time: &str,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats
                 SET last_message_id = ?2, last_message_text = ?3, last_message_time = ?4
                 WHERE chat_key = ?1",
                params![chat_key, message_id, text, time],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_chat_last_message_if_newer(
        &self,
        chat_key: &str,
        message_id: &str,
        text: &str,
        time: &str,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats
                 SET last_message_id = ?2, last_message_text = ?3, last_message_time = ?4
                 WHERE chat_key = ?1
                   AND (last_message_time IS NULL OR last_message_time <= ?4)",
                params![chat_key, message_id, text, time],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_chat_last_message_from(
        &self,
        chat_key: &str,
        msg: &ChatMessage,
        preview: &str,
        only_if_newer: bool,
    ) -> Result<(), ConnectError> {
        let preview_text = if msg.is_deleted() {
            "Сообщение удалено"
        } else {
            preview
        };
        let author_id = (!msg.author_id.trim().is_empty()).then_some(msg.author_id.as_str());
        let author_name = (!msg.author_name.trim().is_empty()).then_some(msg.author_name.as_str());
        let sql = if only_if_newer {
            "UPDATE chats
             SET last_message_id = ?2,
                 last_message_text = ?3,
                 last_message_time = ?4,
                 last_message_author_id = ?5,
                 last_message_author_name = ?6,
                 last_message_is_outgoing = ?7,
                 last_message_read_time = ?8,
                 last_message_type = ?9,
                 last_message_raw = ?10
             WHERE chat_key = ?1
               AND (last_message_time IS NULL OR last_message_time <= ?4)"
        } else {
            "UPDATE chats
             SET last_message_id = ?2,
                 last_message_text = ?3,
                 last_message_time = ?4,
                 last_message_author_id = ?5,
                 last_message_author_name = ?6,
                 last_message_is_outgoing = ?7,
                 last_message_read_time = ?8,
                 last_message_type = ?9,
                 last_message_raw = ?10
             WHERE chat_key = ?1"
        };
        self.conn
            .execute(
                sql,
                params![
                    chat_key,
                    msg.id,
                    preview_text,
                    msg.time,
                    author_id,
                    author_name,
                    if msg.is_outgoing { 1i32 } else { 0i32 },
                    msg.read_time,
                    msg.msg_type,
                    msg.raw_message,
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_chat_xmpp_domain(&self, chat_key: &str) -> Result<Option<String>, ConnectError> {
        let raw: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT xmpp_domain FROM chats WHERE chat_key = ?1",
                params![chat_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(raw
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()))
    }

    pub fn find_peer_xmpp_domain(&self, peer_id: &str) -> Result<Option<String>, ConnectError> {
        if let Some(chat_key) = self.find_chat_key_for_peer(peer_id)? {
            return self.load_chat_xmpp_domain(&chat_key);
        }
        Ok(None)
    }

    pub fn find_chat_key_for_peer(&self, peer_id: &str) -> Result<Option<String>, ConnectError> {
        let p2p_key = format!("p2p:{peer_id}");
        let p2p_exists: Option<i32> = self
            .conn
            .query_row(
                "SELECT 1 FROM chats WHERE chat_key = ?1",
                params![p2p_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        if p2p_exists.is_some() {
            return Ok(Some(p2p_key));
        }

        let business_key = format!("business:{peer_id}");
        let business_exists: Option<i32> = self
            .conn
            .query_row(
                "SELECT 1 FROM chats WHERE chat_key = ?1",
                params![business_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        if business_exists.is_some() {
            return Ok(Some(business_key));
        }
        Ok(None)
    }

    pub fn ensure_p2p_chat_exists(
        &self,
        peer_id: &str,
        fallback_title: &str,
    ) -> Result<String, ConnectError> {
        if let Some(existing) = self.find_chat_key_for_peer(peer_id)? {
            return Ok(existing);
        }

        let agent_name: Option<String> = self
            .conn
            .query_row(
                "SELECT display_name FROM agents WHERE id = ?1",
                params![peer_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let title = agent_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let t = fallback_title.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
            .unwrap_or_else(|| peer_id.to_string());

        let chat_key = format!("p2p:{peer_id}");
        self.conn
            .execute(
                "INSERT OR IGNORE INTO chats (
                    chat_key, kind, target_id, line_id, user_id, title, subtitle,
                    avatar_url, last_message_id, last_message_text, last_message_time,
                    unread_count, pinned_position, xmpp_domain
                 ) VALUES (?1, 'p2p', ?2, NULL, NULL, ?3, ?4, NULL, NULL, '', NULL, 0, NULL, NULL)",
                params![chat_key, peer_id, title, "Коллега"],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(chat_key)
    }

    pub fn ensure_conference_chat_exists(&self, conf_id: &str) -> Result<String, ConnectError> {
        let chat_key = format!("conf:{conf_id}");
        self.conn
            .execute(
                "INSERT OR IGNORE INTO chats (
                    chat_key, kind, target_id, line_id, user_id, title, subtitle,
                    avatar_url, last_message_id, last_message_text, last_message_time,
                    unread_count, pinned_position, xmpp_domain
                 ) VALUES (?1, 'conference', ?2, NULL, NULL, ?3, ?4, NULL, NULL, '', NULL, 0, NULL, NULL)",
                params![chat_key, conf_id, "Конференция", "Конференция"],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(chat_key)
    }

    pub fn ensure_support_line_chat_exists(
        &self,
        current_user_id: &str,
        service_id: &str,
        user_id: &str,
    ) -> Result<String, ConnectError> {
        let is_received = user_id == current_user_id || user_id.is_empty();
        let (chat_key, kind, target_id, effective_user_id, title, subtitle) = if is_received {
            (
                format!("line_rec:{service_id}:{current_user_id}"),
                "line_received",
                service_id,
                current_user_id,
                "Линия поддержки".to_string(),
                "Линия поддержки".to_string(),
            )
        } else {
            let agent_name: Option<String> = self
                .conn
                .query_row(
                    "SELECT display_name FROM agents WHERE id = ?1",
                    params![user_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let title = agent_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| user_id.chars().take(8).collect());
            (
                format!("line_prov:{service_id}:{user_id}"),
                "line_provided",
                user_id,
                user_id,
                title,
                "Линия поддержки".to_string(),
            )
        };
        self.conn
            .execute(
                "INSERT OR IGNORE INTO chats (
                    chat_key, kind, target_id, line_id, user_id, title, subtitle,
                    avatar_url, last_message_id, last_message_text, last_message_time,
                    unread_count, pinned_position, xmpp_domain
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, '', NULL, 0, NULL, NULL)",
                params![
                    chat_key,
                    kind,
                    target_id,
                    service_id,
                    effective_user_id,
                    title,
                    subtitle
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(chat_key)
    }


    pub fn increment_chat_unread(&self, chat_key: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats SET unread_count = unread_count + 1 WHERE chat_key = ?1",
                params![chat_key],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn set_chat_unread(&self, chat_key: &str, unread: i32) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE chats SET unread_count = MAX(0, ?2) WHERE chat_key = ?1",
                params![chat_key, unread],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

}
