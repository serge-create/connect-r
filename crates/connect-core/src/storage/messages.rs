use rusqlite::{params, OptionalExtension};

use crate::error::ConnectError;
use crate::models::{parse_buhphone_message_xml, ChatMessage, MessageReaction};

use super::LocalStore;

impl LocalStore {
    pub fn upsert_messages(&mut self, messages: &[ChatMessage]) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO messages (
                        chat_key, id, author_id, author_name, author_avatar_url,
                        text, raw_message, time, read_time,
                        state, msg_type, is_outgoing,
                        file_id, file_name, file_url, file_size, local_path,
                        is_edited, is_pinned, reply_to_id, reply_preview,
                        forward_from, reactions_json, preview_url, audio_duration
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                        ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                        ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25
                     )
                     ON CONFLICT(chat_key, id) DO UPDATE SET
                        author_id = excluded.author_id,
                        author_name = excluded.author_name,
                        author_avatar_url = COALESCE(excluded.author_avatar_url, messages.author_avatar_url),
                        text = excluded.text,
                        raw_message = COALESCE(excluded.raw_message, messages.raw_message),
                        time = excluded.time,
                        read_time = excluded.read_time,
                        state = excluded.state,
                        msg_type = excluded.msg_type,
                        is_outgoing = excluded.is_outgoing,
                        file_id = COALESCE(excluded.file_id, messages.file_id),
                        file_name = COALESCE(excluded.file_name, messages.file_name),
                        file_url = COALESCE(excluded.file_url, messages.file_url),
                        file_size = COALESCE(excluded.file_size, messages.file_size),
                        local_path = COALESCE(excluded.local_path, messages.local_path),
                        is_edited = MAX(messages.is_edited, excluded.is_edited),
                        is_pinned = excluded.is_pinned,
                        reply_to_id = COALESCE(excluded.reply_to_id, messages.reply_to_id),
                        reply_preview = COALESCE(excluded.reply_preview, messages.reply_preview),
                        forward_from = COALESCE(excluded.forward_from, messages.forward_from),
                        reactions_json = COALESCE(excluded.reactions_json, messages.reactions_json),
                        preview_url = COALESCE(excluded.preview_url, messages.preview_url),
                        audio_duration = COALESCE(excluded.audio_duration, messages.audio_duration)",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;

            for m in messages {
                let reactions_json = if m.reactions.is_empty() {
                    None
                } else {
                    serde_json::to_string(&m.reactions).ok()
                };
                stmt.execute(params![
                    m.chat_key,
                    m.id,
                    m.author_id,
                    m.author_name,
                    m.author_avatar_url,
                    m.text,
                    m.raw_message,
                    m.time,
                    m.read_time,
                    m.state,
                    m.msg_type,
                    if m.is_outgoing { 1i32 } else { 0i32 },
                    m.file_id,
                    m.file_name,
                    m.file_url,
                    m.file_size,
                    m.local_path,
                    if m.is_edited { 1i32 } else { 0i32 },
                    if m.is_pinned { 1i32 } else { 0i32 },
                    m.reply_to_id,
                    m.reply_preview,
                    m.forward_from,
                    reactions_json,
                    m.preview_url,
                    m.audio_duration,
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn load_messages(&self, chat_key: &str) -> Result<Vec<ChatMessage>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, chat_key, author_id, author_name, text, time, read_time,
                        state, msg_type, is_outgoing,
                        file_id, file_name, file_url, file_size, local_path,
                        is_edited, is_pinned, reply_to_id, reply_preview,
                        forward_from, reactions_json, preview_url, audio_duration,
                        author_avatar_url, raw_message
                 FROM messages
                 WHERE chat_key = ?1
                 ORDER BY time ASC, id ASC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![chat_key], map_message_row)
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn find_message_by_id(
        &self,
        chat_key: &str,
        message_id: &str,
    ) -> Result<Option<ChatMessage>, ConnectError> {
        self.conn
            .query_row(
                "SELECT id, chat_key, author_id, author_name, text, time, read_time,
                        state, msg_type, is_outgoing,
                        file_id, file_name, file_url, file_size, local_path,
                        is_edited, is_pinned, reply_to_id, reply_preview,
                        forward_from, reactions_json, preview_url, audio_duration,
                        author_avatar_url, raw_message
                 FROM messages
                 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id],
                map_message_row,
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn find_chat_key_for_message_id(
        &self,
        message_id: &str,
    ) -> Result<Option<String>, ConnectError> {
        self.conn
            .query_row(
                "SELECT chat_key FROM messages WHERE id = ?1 LIMIT 1",
                params![message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn load_pinned_messages(&self, chat_key: &str) -> Result<Vec<ChatMessage>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, chat_key, author_id, author_name, text, time, read_time,
                        state, msg_type, is_outgoing,
                        file_id, file_name, file_url, file_size, local_path,
                        is_edited, is_pinned, reply_to_id, reply_preview,
                        forward_from, reactions_json, preview_url, audio_duration,
                        author_avatar_url, raw_message
                 FROM messages
                 WHERE chat_key = ?1 AND is_pinned = 1
                 ORDER BY time DESC, id DESC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![chat_key], map_message_row)
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn update_message_local_path(
        &self,
        chat_key: &str,
        message_id: &str,
        local_path: &str,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE messages SET local_path = ?3 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id, local_path],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }


    pub fn message_exists(&self, chat_key: &str, message_id: &str) -> Result<bool, ConnectError> {
        let found: Option<i32> = self
            .conn
            .query_row(
                "SELECT 1 FROM messages WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(found.is_some())
    }


    pub fn mark_message_read(
        &self,
        chat_key: &str,
        message_id: &str,
        read_time: &str,
    ) -> Result<bool, ConnectError> {
        let target_time: Option<String> = self
            .conn
            .query_row(
                "SELECT time FROM messages WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        let mut updated = self
            .conn
            .execute(
                "UPDATE messages
                 SET read_time = COALESCE(read_time, ?3),
                     state = CASE WHEN state IN ('sending', 'sent') THEN 'delivered' ELSE state END
                 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id, read_time],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        if let Some(ref t) = target_time {
            updated += self
                .conn
                .execute(
                    "UPDATE messages
                     SET read_time = ?3,
                         state = CASE WHEN state IN ('sending', 'sent') THEN 'delivered' ELSE state END
                     WHERE chat_key = ?1 AND is_outgoing = 1 AND read_time IS NULL AND time <= ?2",
                    params![chat_key, t, read_time],
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let _ = self.conn.execute(
                "UPDATE chats
                 SET last_message_read_time = COALESCE(last_message_read_time, ?3)
                 WHERE chat_key = ?1
                   AND (last_message_id = ?2 OR (last_message_is_outgoing = 1 AND last_message_time <= ?4))",
                params![chat_key, message_id, read_time, t],
            );
        } else {
            let _ = self.conn.execute(
                "UPDATE chats
                 SET last_message_read_time = COALESCE(last_message_read_time, ?3)
                 WHERE chat_key = ?1 AND last_message_id = ?2",
                params![chat_key, message_id, read_time],
            );
        }

        Ok(updated > 0)
    }

    pub fn update_message_text(
        &self,
        chat_key: &str,
        message_id: &str,
        new_text: &str,
    ) -> Result<bool, ConnectError> {
        let updated = self
            .conn
            .execute(
                "UPDATE messages SET text = ?3, raw_message = NULL, is_edited = 1 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id, new_text],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        self.conn
            .execute(
                "UPDATE chats SET last_message_text = ?3, last_message_raw = NULL
                 WHERE chat_key = ?1 AND last_message_id = ?2",
                params![chat_key, message_id, new_text],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        Ok(updated > 0)
    }

    pub fn set_message_pinned(
        &self,
        chat_key: &str,
        message_id: &str,
        pinned: bool,
    ) -> Result<bool, ConnectError> {
        let updated = if !pinned && message_id == "00000000-0000-0000-0000-000000000000" {
            self.conn
                .execute(
                    "UPDATE messages SET is_pinned = 0 WHERE chat_key = ?1 AND is_pinned = 1",
                    params![chat_key],
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?
        } else {
            self.conn
                .execute(
                    "UPDATE messages SET is_pinned = ?3 WHERE chat_key = ?1 AND id = ?2",
                    params![chat_key, message_id, if pinned { 1i32 } else { 0i32 }],
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?
        };
        Ok(updated > 0)
    }

    pub fn apply_message_reaction(
        &self,
        chat_key: &str,
        message_id: &str,
        user_id: &str,
        value: Option<&str>,
    ) -> Result<bool, ConnectError> {
        let existing: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT reactions_json FROM messages WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let Some(raw_opt) = existing else {
            return Ok(false);
        };
        let mut reactions: Vec<MessageReaction> = raw_opt
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        reactions.retain(|r| r.user_id != user_id);
        if let Some(val) = value.map(str::trim).filter(|s| !s.is_empty()) {
            reactions.push(MessageReaction {
                user_id: user_id.to_string(),
                value: val.to_string(),
            });
        }
        let encoded = if reactions.is_empty() {
            None
        } else {
            serde_json::to_string(&reactions).ok()
        };
        let updated = self
            .conn
            .execute(
                "UPDATE messages SET reactions_json = ?3 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id, encoded],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(updated > 0)
    }

    pub fn delete_message(&self, chat_key: &str, message_id: &str) -> Result<bool, ConnectError> {
        // Original 1C-Connect uses soft-delete (`MessageState.DELETED = "D"`),
        // keeping a compact "Сообщение удалено" placeholder in the timeline.
        let updated = self
            .conn
            .execute(
                "UPDATE messages
                 SET text = '',
                     raw_message = NULL,
                     state = 'D',
                     is_edited = 0,
                     is_pinned = 0,
                     reply_to_id = NULL,
                     reply_preview = NULL,
                     forward_from = NULL,
                     reactions_json = NULL,
                     file_id = NULL,
                     file_name = NULL,
                     file_url = NULL,
                     file_size = NULL,
                     local_path = NULL,
                     preview_url = NULL,
                     audio_duration = NULL
                 WHERE chat_key = ?1 AND id = ?2",
                params![chat_key, message_id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        self.conn
            .execute(
                "UPDATE chats
                 SET last_message_text = 'Сообщение удалено',
                     last_message_raw = NULL
                 WHERE chat_key = ?1 AND last_message_id = ?2",
                params![chat_key, message_id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        Ok(updated > 0)
    }

    pub fn update_message_state(
        &self,
        chat_key: &str,
        message_id: &str,
        state: &str,
    ) -> Result<bool, ConnectError> {
        let updated = self
            .conn
            .execute(
                "UPDATE messages
                 SET state = ?3
                 WHERE chat_key = ?1 AND id = ?2 AND state IN ('sending', 'sent')",
                params![chat_key, message_id, state],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(updated > 0)
    }

}

fn map_message_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessage> {
    let reactions_raw: Option<String> = row.get(20)?;
    let reactions: Vec<MessageReaction> = reactions_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let mut msg = ChatMessage {
        id: row.get(0)?,
        chat_key: row.get(1)?,
        author_id: row.get(2)?,
        author_name: row.get(3)?,
        author_avatar_url: row.get(23)?,
        text: row.get(4)?,
        raw_message: row.get(24)?,
        time: row.get(5)?,
        read_time: row.get(6)?,
        state: row.get(7)?,
        msg_type: row.get(8)?,
        is_outgoing: row.get::<_, i32>(9)? != 0,
        file_id: row.get(10)?,
        file_name: row.get(11)?,
        file_url: row.get(12)?,
        file_size: row.get(13)?,
        local_path: row.get(14)?,
        is_edited: row.get::<_, i32>(15)? != 0,
        is_pinned: row.get::<_, i32>(16)? != 0,
        reply_to_id: row.get(17)?,
        reply_preview: row.get(18)?,
        forward_from: row.get(19)?,
        reactions,
        preview_url: row.get(21)?,
        audio_duration: row.get(22)?,
    };
    if !msg.is_deleted() && msg.text.contains("<buhphone") && msg.text.contains("</buhphone>") {
        if msg.raw_message.is_none() {
            msg.raw_message = Some(msg.text.clone());
        }
        if let Some(xml) = parse_buhphone_message_xml(&msg.text) {
            if msg.file_name.is_none() {
                msg.file_name = xml.filename;
            }
            if msg.file_size.is_none() {
                msg.file_size = xml.filesize;
            }
            let is_file = msg.msg_type == 70
                || msg.file_id.is_some()
                || msg.file_name.is_some()
                || msg.file_url.is_some();
            msg.text = if is_file {
                xml.comment.unwrap_or_default()
            } else {
                xml.body
                    .or(xml.comment)
                    .unwrap_or_else(|| "[Системное сообщение]".to_string())
            };
        }
    }
    Ok(msg)
}

