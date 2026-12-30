use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::sync::watch;
use tracing::info;

use crate::error::ConnectError;
use crate::models::{extract_raw_message, ChatKind, ChatMessage};
use crate::storage::LocalStore;
use crate::xmpp::{
    parse_jid_localpart, run_xmpp_loop, xmpp_timestamp_to_iso, ParsedMessage, RealtimeEvent,
    XmppCommand, XmppConfig, XmppTimings,
};

use super::{
    extract_legacy_forward_body, strip_legacy_forward_comment, ConnectService, XmppHandle,
};

impl ConnectService {
    // ------------------------------------------------------------------------
    // Realtime XMPP lifecycle & incoming stanza persistence
    // ------------------------------------------------------------------------

    pub fn start_realtime(
        &self,
        events: UnboundedSender<RealtimeEvent>,
    ) -> Result<bool, ConnectError> {
        let handle = tokio::runtime::Handle::current();
        self.start_realtime_on(&handle, events)
    }

    pub fn start_realtime_on(
        &self,
        rt: &tokio::runtime::Handle,
        events: UnboundedSender<RealtimeEvent>,
    ) -> Result<bool, ConnectError> {
        let Some(session) = self.load_saved_session()? else {
            self.stop_realtime();
            return Ok(false);
        };
        let Some(config) = XmppConfig::from_session(&session) else {
            info!("XMPP endpoint/credentials missing in session; staying on REST polling fallback");
            self.stop_realtime();
            return Ok(false);
        };
        self.start_realtime_with_config_on(rt, config, XmppTimings::default(), events);
        Ok(true)
    }

    pub fn start_realtime_with_config_on(
        &self,
        rt: &tokio::runtime::Handle,
        config: XmppConfig,
        timings: XmppTimings,
        events: UnboundedSender<RealtimeEvent>,
    ) {
        let Ok(mut state) = self.realtime.lock() else {
            return;
        };
        if let Some(old) = state.handle.take() {
            old.stop();
        }
        state.sink = Some((rt.clone(), events.clone()));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let svc = self.clone();
        let task = rt.spawn(async move {
            run_xmpp_loop(config, timings, svc, events, cmd_rx, shutdown_rx).await;
        });
        state.handle = Some(XmppHandle {
            shutdown_tx,
            cmd_tx,
            task,
        });
    }

    pub fn send_xmpp_command(&self, cmd: XmppCommand) -> Result<(), ConnectError> {
        let state = self
            .realtime
            .lock()
            .map_err(|_| ConnectError::Storage("realtime mutex poisoned".to_string()))?;
        let Some(ref handle) = state.handle else {
            return Err(ConnectError::Network("XMPP не подключён".to_string()));
        };
        handle
            .cmd_tx
            .send(cmd)
            .map_err(|_| ConnectError::Network("Канал XMPP закрыт".to_string()))
    }

    pub fn stop_realtime(&self) {
        if let Ok(mut state) = self.realtime.lock() {
            state.sink = None;
            if let Some(handle) = state.handle.take() {
                handle.stop();
            }
        }
    }

    pub(crate) fn find_chat_key_for_peer(
        &self,
        peer_id: &str,
    ) -> Result<Option<String>, ConnectError> {
        self.lock_store()?.find_chat_key_for_peer(peer_id)
    }

    pub(crate) fn handle_incoming_p2p_replica(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, ChatMessage)>, ConnectError> {
        let message_id = msg
            .field("message_id")
            .or_else(|| msg.field("uid"))
            .map(str::to_string);
        let Some(message_id) = message_id else {
            return Ok(None);
        };
        let from_local = parse_jid_localpart(&msg.from);
        let author_id = msg
            .field("author_id")
            .or(if from_local.is_empty() {
                None
            } else {
                Some(from_local)
            })
            .unwrap_or("")
            .to_string();
        if author_id.is_empty() {
            return Ok(None);
        }
        let recipient_id = msg.field("recepient_id").unwrap_or("").to_string();
        let is_outgoing = author_id == self_agent_id;
        let peer_id = if is_outgoing {
            if !recipient_id.is_empty() {
                recipient_id
            } else {
                parse_jid_localpart(&msg.to).to_string()
            }
        } else {
            author_id.clone()
        };
        if peer_id.is_empty() {
            return Ok(None);
        }

        let text = msg.body.clone().unwrap_or_default();
        let time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());

        let mut store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }

        let agents_map = store.load_agents_map()?;
        let agent_avatars = store.load_agent_avatars_map()?;
        let chat_key = store.ensure_p2p_chat_exists(&peer_id, "")?;
        let existed = store.message_exists(&chat_key, &message_id)?;
        let author_name = if is_outgoing {
            session.user_display_name.clone()
        } else {
            agents_map
                .get(&author_id)
                .cloned()
                .unwrap_or_else(|| author_id.chars().take(8).collect())
        };
        let author_avatar_url = agent_avatars.get(&author_id).cloned();

        let (reply_to_id, reply_preview, forward_from) =
            extract_incoming_link_fields(&store, &chat_key, msg);
        let display_text = if forward_from.is_some() {
            strip_legacy_forward_comment(&text)
        } else {
            text.clone()
        };
        let raw_message = extract_raw_message(1, &text, false);
        let chat_preview = if !display_text.trim().is_empty() {
            display_text.clone()
        } else {
            reply_preview
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "[Пересланное сообщение]".to_string())
        };

        let chat_msg = ChatMessage {
            id: message_id.clone(),
            chat_key: chat_key.clone(),
            author_id,
            author_name,
            author_avatar_url,
            text: display_text,
            raw_message,
            time: time.clone(),
            read_time: None,
            state: if is_outgoing {
                "sent".to_string()
            } else {
                "delivered".to_string()
            },
            msg_type: 1,
            is_outgoing,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id,
            reply_preview,
            forward_from,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };

        store.upsert_messages(std::slice::from_ref(&chat_msg))?;
        store.update_chat_last_message_from(&chat_key, &chat_msg, &chat_preview, true)?;
        if !existed && !is_outgoing {
            store.increment_chat_unread(&chat_key)?;
        }
        Ok(Some((chat_key, chat_msg)))
    }

    pub(crate) fn handle_incoming_p2p_echo(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("uid").or_else(|| msg.field("message_id")) else {
            return Ok(None);
        };
        let from_local = parse_jid_localpart(&msg.from);
        let peer_id = msg
            .field("recepient_id")
            .or_else(|| msg.field("receiver_id"))
            .unwrap_or_else(|| {
                if from_local == self_agent_id {
                    parse_jid_localpart(&msg.to)
                } else {
                    from_local
                }
            });
        if peer_id.is_empty() {
            return Ok(None);
        }
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        store.update_message_state(&chat_key, message_id, "sent")?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_p2p_edit(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let new_text = msg.body.clone().unwrap_or_default();
        let author_id = msg
            .field("author_id")
            .unwrap_or_else(|| parse_jid_localpart(&msg.from));
        let peer_id = if author_id == self_agent_id {
            msg.field("recepient_id")
                .unwrap_or_else(|| parse_jid_localpart(&msg.to))
        } else {
            author_id
        };
        if peer_id.is_empty() {
            return Ok(None);
        }
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_p2p_remove(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let author_id = msg
            .field("author_id")
            .unwrap_or_else(|| parse_jid_localpart(&msg.from));
        let peer_id = if author_id == self_agent_id {
            msg.field("recepient_id")
                .unwrap_or_else(|| parse_jid_localpart(&msg.to))
        } else {
            author_id
        };
        if peer_id.is_empty() {
            return Ok(None);
        }
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_read_p2p(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<RealtimeEvent>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let author_id = msg.field("author_id").unwrap_or("").to_string();
        let receiver_id = msg.field("receiver_id").unwrap_or("").to_string();
        let remaining_unread = msg
            .field("remaining_unread")
            .and_then(|s| s.parse::<i32>().ok());
        let peer_id = if receiver_id == self_agent_id && !author_id.is_empty() {
            author_id.as_str()
        } else if author_id == self_agent_id && !receiver_id.is_empty() {
            receiver_id.as_str()
        } else {
            parse_jid_localpart(&msg.from)
        };
        if peer_id.is_empty() {
            return Ok(None);
        }
        let read_time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());

        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        store.mark_message_read(&chat_key, message_id, &read_time)?;
        if receiver_id == self_agent_id {
            if let Some(unread) = remaining_unread {
                store.set_chat_unread(&chat_key, unread)?;
            }
        }
        Ok(Some(RealtimeEvent::ReadReceipt {
            chat_key,
            message_id: message_id.to_string(),
            author_id,
            receiver_id,
            remaining_unread,
        }))
    }

    pub(crate) fn handle_incoming_conference_replica(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, ChatMessage)>, ConnectError> {
        let Some(message_id) = msg.field("uid").or_else(|| msg.field("message_id")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let author_id = msg.field("author_id").unwrap_or("").to_string();
        if author_id.is_empty() {
            return Ok(None);
        }
        let is_outgoing = author_id == self_agent_id;
        let text = msg.body.clone().unwrap_or_default();
        let time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());

        let mut store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let agents_map = store.load_agents_map()?;
        let agent_avatars = store.load_agent_avatars_map()?;
        let chat_key = store.ensure_conference_chat_exists(conf_id)?;
        let existed = store.message_exists(&chat_key, message_id)?;
        let author_name = if is_outgoing {
            session.user_display_name.clone()
        } else {
            agents_map
                .get(&author_id)
                .cloned()
                .unwrap_or_else(|| author_id.chars().take(8).collect())
        };
        let author_avatar_url = agent_avatars.get(&author_id).cloned();
        let (reply_to_id, reply_preview, forward_from) =
            extract_incoming_link_fields(&store, &chat_key, msg);
        let display_text = if forward_from.is_some() {
            strip_legacy_forward_comment(&text)
        } else {
            text.clone()
        };
        let raw_message = extract_raw_message(1, &text, false);
        let chat_preview = if !display_text.trim().is_empty() {
            display_text.clone()
        } else {
            reply_preview
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "[Пересланное сообщение]".to_string())
        };
        let chat_msg = ChatMessage {
            id: message_id.to_string(),
            chat_key: chat_key.clone(),
            author_id,
            author_name,
            author_avatar_url,
            text: display_text,
            raw_message,
            time: time.clone(),
            read_time: None,
            state: if is_outgoing {
                "sent".to_string()
            } else {
                "delivered".to_string()
            },
            msg_type: 1,
            is_outgoing,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id,
            reply_preview,
            forward_from,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };
        store.upsert_messages(std::slice::from_ref(&chat_msg))?;
        store.update_chat_last_message_from(&chat_key, &chat_msg, &chat_preview, true)?;
        if !existed && !is_outgoing {
            store.increment_chat_unread(&chat_key)?;
        }
        Ok(Some((chat_key, chat_msg)))
    }

    pub(crate) fn handle_incoming_conference_edit(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let new_text = msg.body.clone().unwrap_or_default();
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = format!("conf:{conf_id}");
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_conference_remove(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = format!("conf:{conf_id}");
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_conference_read(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<RealtimeEvent>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let author_id = msg.field("author_id").unwrap_or("").to_string();
        let receiver_id = msg.field("receiver_id").unwrap_or("").to_string();
        let remaining_unread = msg
            .field("remaining_unread")
            .and_then(|s| s.parse::<i32>().ok());
        let read_time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = format!("conf:{conf_id}");
        store.mark_message_read(&chat_key, message_id, &read_time)?;
        if receiver_id == self_agent_id {
            if let Some(unread) = remaining_unread {
                store.set_chat_unread(&chat_key, unread)?;
            }
        }
        Ok(Some(RealtimeEvent::ReadReceipt {
            chat_key,
            message_id: message_id.to_string(),
            author_id,
            receiver_id,
            remaining_unread,
        }))
    }

    pub(crate) fn handle_incoming_line_replica(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, ChatMessage)>, ConnectError> {
        let Some(message_id) = msg.field("uid").or_else(|| msg.field("message_id")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let user_id = msg.field("user_id").unwrap_or(self_agent_id);
        let author_id = msg.field("author_id").unwrap_or("").to_string();
        if author_id.is_empty() {
            return Ok(None);
        }
        let is_outgoing = author_id == self_agent_id;
        let text = msg.body.clone().unwrap_or_default();
        let time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());
        let mut store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let agents_map = store.load_agents_map()?;
        let agent_avatars = store.load_agent_avatars_map()?;
        let chat_key = store.ensure_support_line_chat_exists(self_agent_id, service_id, user_id)?;
        let existed = store.message_exists(&chat_key, message_id)?;
        let author_name = if is_outgoing {
            session.user_display_name.clone()
        } else {
            agents_map
                .get(&author_id)
                .cloned()
                .unwrap_or_else(|| author_id.chars().take(8).collect())
        };
        let author_avatar_url = agent_avatars.get(&author_id).cloned();
        let (reply_to_id, reply_preview, forward_from) =
            extract_incoming_link_fields(&store, &chat_key, msg);
        let display_text = if forward_from.is_some() {
            strip_legacy_forward_comment(&text)
        } else {
            text.clone()
        };
        let raw_message = extract_raw_message(1, &text, false);
        let chat_preview = if !display_text.trim().is_empty() {
            display_text.clone()
        } else {
            reply_preview
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "[Пересланное сообщение]".to_string())
        };
        let chat_msg = ChatMessage {
            id: message_id.to_string(),
            chat_key: chat_key.clone(),
            author_id,
            author_name,
            author_avatar_url,
            text: display_text,
            raw_message,
            time: time.clone(),
            read_time: None,
            state: if is_outgoing {
                "sent".to_string()
            } else {
                "delivered".to_string()
            },
            msg_type: 1,
            is_outgoing,
            file_id: None,
            file_name: None,
            file_url: None,
            file_size: None,
            local_path: None,
            is_edited: false,
            is_pinned: false,
            reply_to_id,
            reply_preview,
            forward_from,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };
        store.upsert_messages(std::slice::from_ref(&chat_msg))?;
        store.update_chat_last_message_from(&chat_key, &chat_msg, &chat_preview, true)?;
        if !existed && !is_outgoing {
            store.increment_chat_unread(&chat_key)?;
        }
        Ok(Some((chat_key, chat_msg)))
    }

    pub(crate) fn handle_incoming_line_edit(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let user_id = msg.field("user_id").unwrap_or(self_agent_id);
        let new_text = msg.body.clone().unwrap_or_default();
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = line_chat_key(self_agent_id, service_id, user_id);
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_line_remove(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let user_id = msg.field("user_id").unwrap_or(self_agent_id);
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = line_chat_key(self_agent_id, service_id, user_id);
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_line_read(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<RealtimeEvent>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let owner_user_id = msg
            .field("owner_user_id")
            .or_else(|| msg.field("user_id"))
            .unwrap_or(self_agent_id);
        let receiver_id = msg.field("receiver_id").unwrap_or("").to_string();
        let remaining_unread = msg
            .field("remaining_unread")
            .and_then(|s| s.parse::<i32>().ok());
        let read_time = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = line_chat_key(self_agent_id, service_id, owner_user_id);
        store.mark_message_read(&chat_key, message_id, &read_time)?;
        if receiver_id == self_agent_id {
            if let Some(unread) = remaining_unread {
                store.set_chat_unread(&chat_key, unread)?;
            }
        }
        Ok(Some(RealtimeEvent::ReadReceipt {
            chat_key,
            message_id: message_id.to_string(),
            author_id: owner_user_id.to_string(),
            receiver_id,
            remaining_unread,
        }))
    }

    pub(crate) fn handle_incoming_pin_change(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
        pinned: bool,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id") else {
            return Ok(None);
        };
        let chat_type = msg.field("type").unwrap_or("");
        let chat_id = msg.field("chat_id").unwrap_or("");
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = resolve_event_chat_key(&store, self_agent_id, chat_type, chat_id, message_id)?;
        let Some(chat_key) = chat_key else {
            return Ok(None);
        };
        store.set_message_pinned(&chat_key, message_id, pinned)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_reaction_change(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
        is_add: bool,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id") else {
            return Ok(None);
        };
        let Some(agent_id) = msg.field("agent_id") else {
            return Ok(None);
        };
        let chat_type = msg.field("type").unwrap_or("");
        let chat_id = msg.field("chat_id").unwrap_or("");
        let value = if is_add { msg.field("value") } else { None };
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = resolve_event_chat_key(&store, self_agent_id, chat_type, chat_id, message_id)?;
        let Some(chat_key) = chat_key else {
            return Ok(None);
        };
        store.apply_message_reaction(&chat_key, message_id, agent_id, value)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

}

fn line_chat_key(self_agent_id: &str, service_id: &str, user_id: &str) -> String {
    if user_id == self_agent_id || user_id.is_empty() {
        format!("line_rec:{service_id}:{self_agent_id}")
    } else {
        format!("line_prov:{service_id}:{user_id}")
    }
}

fn resolve_event_chat_key(
    store: &LocalStore,
    self_agent_id: &str,
    chat_type: &str,
    chat_id: &str,
    message_id: &str,
) -> Result<Option<String>, ConnectError> {
    if !chat_id.is_empty() {
        match chat_type.to_ascii_lowercase().as_str() {
            "p2p" => {
                if let Some(key) = store.find_chat_key_for_peer(chat_id)? {
                    return Ok(Some(key));
                }
            }
            "group" | "conference" => {
                return Ok(Some(format!("conf:{chat_id}")));
            }
            "line" | "service" => {
                // Match against known line chats first because user_id may be a UUID containing hyphens.
                if let Ok(chats) = store.load_chats() {
                    if let Some(found) = chats.into_iter().find(|c| {
                        matches!(
                            c.kind,
                            ChatKind::SupportLineReceived | ChatKind::SupportLineProvided
                        ) && {
                            let line_id = c.line_id.as_deref().unwrap_or(&c.target_id);
                            let owner = c.user_id.as_deref().unwrap_or(self_agent_id);
                            format!("{owner}-{line_id}") == chat_id
                        }
                    }) {
                        return Ok(Some(found.chat_key));
                    }
                }
                if let Some(by_msg) = store.find_chat_key_for_message_id(message_id)? {
                    return Ok(Some(by_msg));
                }
                if let Some((user_id, service_id)) = chat_id.split_once('-') {
                    if !service_id.is_empty() {
                        return Ok(Some(line_chat_key(self_agent_id, service_id, user_id)));
                    }
                }
            }
            _ => {}
        }
    }
    store.find_chat_key_for_message_id(message_id)
}

fn extract_incoming_link_fields(
    store: &LocalStore,
    chat_key: &str,
    msg: &ParsedMessage,
) -> (Option<String>, Option<String>, Option<String>) {
    let reply_to_id = msg.field("reply_to").map(str::to_string);
    let forward_msg_id = msg.field("forward_message_id").filter(|s| !s.is_empty());
    let reply_preview = if let Some(rid) = reply_to_id.as_deref() {
        store
            .find_message_by_id(chat_key, rid)
            .ok()
            .flatten()
            .map(|m| m.text)
    } else if let Some(fid) = forward_msg_id {
        store
            .find_message_by_id(chat_key, fid)
            .ok()
            .flatten()
            .map(|m| m.text)
            .or_else(|| msg.body.as_deref().and_then(extract_legacy_forward_body))
    } else {
        None
    };
    let forward_from = forward_msg_id.map(|_| {
        msg.field("forward_from_type")
            .unwrap_or("Сообщение")
            .to_string()
    });
    (reply_to_id, reply_preview, forward_from)
}

