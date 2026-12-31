use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::sync::watch;
use tracing::{info, warn};

use crate::error::ConnectError;
use crate::models::{extract_raw_message, ChatKind, ChatMessage};
use crate::storage::LocalStore;
use crate::xmpp::{
    parse_jid_localpart, parse_jid_resource, run_xmpp_loop, xmpp_timestamp_to_iso, ParsedMessage,
    RealtimeEvent, XmppCommand, XmppConfig, XmppTimings,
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
        xmpp_domain: &str,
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
        let preliminary_peer = msg
            .field("author_id")
            .filter(|a| *a != self_agent_id)
            .or_else(|| {
                msg.field("recepient_id")
                    .filter(|r| !r.is_empty() && *r != self_agent_id)
            })
            .unwrap_or(from_local);
        let stored_domain = if !preliminary_peer.is_empty() {
            self.lock_store()
                .ok()
                .and_then(|s| s.find_peer_xmpp_domain(preliminary_peer).ok().flatten())
        } else {
            None
        };
        let author_id = if is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref()) {
            msg.field("author_id").unwrap_or("").to_string()
        } else {
            if !from_matches_user_domain(&msg.from, xmpp_domain, stored_domain.as_deref())
                || from_local.is_empty()
            {
                warn!(from = %msg.from, "Rejecting P2P replica from untrusted JID");
                return Ok(None);
            }
            if let Some(claimed) = msg.field("author_id") {
                if claimed != from_local {
                    warn!(
                        from = %msg.from,
                        claimed_author = claimed,
                        "Rejecting P2P replica with spoofed author_id"
                    );
                    return Ok(None);
                }
            }
            from_local.to_string()
        };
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
        xmpp_domain: &str,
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
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        if !is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref())
            && (!from_matches_user_domain(&msg.from, xmpp_domain, stored_domain.as_deref())
                || (from_local != self_agent_id && from_local != peer_id))
        {
            warn!(from = %msg.from, peer_id, "Rejecting P2P echo from untrusted sender");
            return Ok(None);
        }
        store.update_message_state(&chat_key, message_id, "sent")?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_p2p_edit(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let new_text = msg.body.clone().unwrap_or_default();
        let from_local = parse_jid_localpart(&msg.from);
        let preliminary_peer = msg
            .field("author_id")
            .filter(|a| *a != self_agent_id)
            .or_else(|| {
                msg.field("recepient_id")
                    .filter(|r| !r.is_empty() && *r != self_agent_id)
            })
            .unwrap_or(from_local);
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let stored_domain = if !preliminary_peer.is_empty() {
            store.find_peer_xmpp_domain(preliminary_peer)?
        } else {
            None
        };
        let author_id = if is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref()) {
            msg.field("author_id").unwrap_or("")
        } else {
            if !from_matches_user_domain(&msg.from, xmpp_domain, stored_domain.as_deref())
                || from_local.is_empty()
            {
                warn!(from = %msg.from, "Rejecting P2P edit from untrusted JID");
                return Ok(None);
            }
            if let Some(claimed) = msg.field("author_id") {
                if claimed != from_local {
                    warn!(
                        from = %msg.from,
                        claimed_author = claimed,
                        "Rejecting P2P edit with spoofed author_id"
                    );
                    return Ok(None);
                }
            }
            from_local
        };
        let peer_id = if author_id == self_agent_id {
            msg.field("recepient_id")
                .unwrap_or_else(|| parse_jid_localpart(&msg.to))
        } else {
            author_id
        };
        if peer_id.is_empty() {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty()
                && (author_id.is_empty() || existing.author_id != author_id)
            {
                warn!(
                    chat_key = %chat_key,
                    message_id,
                    existing_author = %existing.author_id,
                    sender = author_id,
                    "Rejecting P2P edit: sender is not original message author"
                );
                return Ok(None);
            }
        }
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_p2p_remove(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let from_local = parse_jid_localpart(&msg.from);
        let preliminary_peer = msg
            .field("author_id")
            .filter(|a| *a != self_agent_id)
            .or_else(|| {
                msg.field("recepient_id")
                    .filter(|r| !r.is_empty() && *r != self_agent_id)
            })
            .unwrap_or(from_local);
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let stored_domain = if !preliminary_peer.is_empty() {
            store.find_peer_xmpp_domain(preliminary_peer)?
        } else {
            None
        };
        let author_id = if is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref()) {
            msg.field("author_id").unwrap_or("")
        } else {
            if !from_matches_user_domain(&msg.from, xmpp_domain, stored_domain.as_deref())
                || from_local.is_empty()
            {
                warn!(from = %msg.from, "Rejecting P2P remove from untrusted JID");
                return Ok(None);
            }
            if let Some(claimed) = msg.field("author_id") {
                if claimed != from_local {
                    warn!(
                        from = %msg.from,
                        claimed_author = claimed,
                        "Rejecting P2P remove with spoofed author_id"
                    );
                    return Ok(None);
                }
            }
            from_local
        };
        let peer_id = if author_id == self_agent_id {
            msg.field("recepient_id")
                .unwrap_or_else(|| parse_jid_localpart(&msg.to))
        } else {
            author_id
        };
        if peer_id.is_empty() {
            return Ok(None);
        }
        let Some(chat_key) = store.find_chat_key_for_peer(peer_id)? else {
            return Ok(None);
        };
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty()
                && (author_id.is_empty() || existing.author_id != author_id)
            {
                warn!(
                    chat_key = %chat_key,
                    message_id,
                    existing_author = %existing.author_id,
                    sender = author_id,
                    "Rejecting P2P remove: sender is not original message author"
                );
                return Ok(None);
            }
        }
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_read_p2p(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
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
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        if !is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref()) {
            let from_local = parse_jid_localpart(&msg.from);
            let reader_ok = (!receiver_id.is_empty() && from_local == receiver_id)
                || (receiver_id.is_empty() && from_local == author_id);
            if !from_matches_user_domain(&msg.from, xmpp_domain, stored_domain.as_deref())
                || from_local.is_empty()
                || !reader_ok
            {
                warn!(from = %msg.from, "Rejecting P2P read receipt from untrusted sender");
                return Ok(None);
            }
        }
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
        xmpp_domain: &str,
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
        let stored_domain = store.load_chat_xmpp_domain(&format!("conf:{conf_id}"))?;
        if !validate_muc_or_self_from(
            &msg.from,
            conf_id,
            Some(&author_id),
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, conf_id, "Rejecting conference replica from untrusted JID");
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
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let author_id = msg
            .field("author_id")
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| muc_fallback_author_from_resource(&msg.from));
        let new_text = msg.body.clone().unwrap_or_default();
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = format!("conf:{conf_id}");
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        let is_server = is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref());
        if !validate_muc_or_self_from(
            &msg.from,
            conf_id,
            author_id,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, conf_id, "Rejecting conference edit from untrusted JID");
            return Ok(None);
        }
        if !is_server && author_id.is_none() {
            warn!(from = %msg.from, conf_id, message_id, "Rejecting conference edit: missing author_id");
            return Ok(None);
        }
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty() {
                let author_ok = if is_server {
                    author_id.is_none_or(|a| a == existing.author_id)
                } else {
                    author_id == Some(existing.author_id.as_str())
                };
                if !author_ok {
                    warn!(chat_key = %chat_key, message_id, "Rejecting conference edit: author mismatch");
                    return Ok(None);
                }
            }
        }
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_conference_remove(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let author_id = msg
            .field("author_id")
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| muc_fallback_author_from_resource(&msg.from));
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = format!("conf:{conf_id}");
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        let is_server = is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref());
        if !validate_muc_or_self_from(
            &msg.from,
            conf_id,
            author_id,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, conf_id, "Rejecting conference remove from untrusted JID");
            return Ok(None);
        }
        if !is_server && author_id.is_none() {
            warn!(from = %msg.from, conf_id, message_id, "Rejecting conference remove: missing author_id");
            return Ok(None);
        }
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty() {
                let author_ok = if is_server {
                    author_id.is_none_or(|a| a == existing.author_id)
                } else {
                    author_id == Some(existing.author_id.as_str())
                };
                if !author_ok {
                    warn!(chat_key = %chat_key, message_id, "Rejecting conference remove: author mismatch");
                    return Ok(None);
                }
            }
        }
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_conference_set_options(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, bool)>, ConnectError> {
        let Some(agent_id) = msg.field("agent_id") else {
            return Ok(None);
        };
        // Per original 1C-Connect contract: `<notifications_enabled>` in
        // `conference/set_options` is per-user multi-device sync and MUST ONLY
        // be applied when `agent_id == current_agent_id`.
        if agent_id != self_agent_id {
            return Ok(None);
        }
        let Some(conf_id) = msg.field("conference_id") else {
            return Ok(None);
        };
        let Some(raw_enabled) = msg.field("notifications_enabled") else {
            return Ok(None);
        };
        let enabled = if raw_enabled.eq_ignore_ascii_case("true") || raw_enabled == "1" {
            true
        } else if raw_enabled.eq_ignore_ascii_case("false") || raw_enabled == "0" {
            false
        } else {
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
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        if !validate_muc_or_self_from(
            &msg.from,
            conf_id,
            Some(self_agent_id),
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, conf_id, "Rejecting conference set_options from untrusted JID");
            return Ok(None);
        }
        store.update_chat_notifications_enabled(&chat_key, enabled)?;
        Ok(Some((chat_key, enabled)))
    }

    pub(crate) fn handle_incoming_conference_read(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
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
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        if !validate_muc_or_self_from(
            &msg.from,
            conf_id,
            None,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, conf_id, "Rejecting conference read receipt from untrusted JID");
            return Ok(None);
        }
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
        xmpp_domain: &str,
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
        let room_id = format!("{user_id}-{service_id}");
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
        let expected_chat_key = line_chat_key(self_agent_id, service_id, user_id);
        let stored_domain = store.load_chat_xmpp_domain(&expected_chat_key)?;
        if !validate_muc_or_self_from(
            &msg.from,
            &room_id,
            Some(&author_id),
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, room_id, "Rejecting support line replica from untrusted JID");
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
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let user_id = msg.field("user_id").unwrap_or(self_agent_id);
        let author_id = msg
            .field("author_id")
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| muc_fallback_author_from_resource(&msg.from));
        let room_id = format!("{user_id}-{service_id}");
        let new_text = msg.body.clone().unwrap_or_default();
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = line_chat_key(self_agent_id, service_id, user_id);
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        let is_server = is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref());
        if !validate_muc_or_self_from(
            &msg.from,
            &room_id,
            author_id,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, room_id, "Rejecting support line edit from untrusted JID");
            return Ok(None);
        }
        if !is_server && author_id.is_none() {
            warn!(from = %msg.from, room_id, message_id, "Rejecting support line edit: missing author_id");
            return Ok(None);
        }
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty() {
                let author_ok = if is_server {
                    author_id.is_none_or(|a| a == existing.author_id)
                } else {
                    author_id == Some(existing.author_id.as_str())
                };
                if !author_ok {
                    warn!(chat_key = %chat_key, message_id, "Rejecting line edit: author mismatch");
                    return Ok(None);
                }
            }
        }
        store.update_message_text(&chat_key, message_id, &new_text)?;
        Ok(Some((chat_key, message_id.to_string(), new_text)))
    }

    pub(crate) fn handle_incoming_line_remove(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id").or_else(|| msg.field("uid")) else {
            return Ok(None);
        };
        let Some(service_id) = msg.field("service_id") else {
            return Ok(None);
        };
        let user_id = msg.field("user_id").unwrap_or(self_agent_id);
        let author_id = msg
            .field("author_id")
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| muc_fallback_author_from_resource(&msg.from));
        let room_id = format!("{user_id}-{service_id}");
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let chat_key = line_chat_key(self_agent_id, service_id, user_id);
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        let is_server = is_server_from(&msg.from, xmpp_domain, stored_domain.as_deref());
        if !validate_muc_or_self_from(
            &msg.from,
            &room_id,
            author_id,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, room_id, "Rejecting support line remove from untrusted JID");
            return Ok(None);
        }
        if !is_server && author_id.is_none() {
            warn!(from = %msg.from, room_id, message_id, "Rejecting support line remove: missing author_id");
            return Ok(None);
        }
        if let Some(existing) = store.find_message_by_id(&chat_key, message_id)? {
            if !existing.author_id.is_empty() {
                let author_ok = if is_server {
                    author_id.is_none_or(|a| a == existing.author_id)
                } else {
                    author_id == Some(existing.author_id.as_str())
                };
                if !author_ok {
                    warn!(chat_key = %chat_key, message_id, "Rejecting line remove: author mismatch");
                    return Ok(None);
                }
            }
        }
        store.delete_message(&chat_key, message_id)?;
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_line_read(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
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
        let room_id = format!("{owner_user_id}-{service_id}");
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
        let stored_domain = store.load_chat_xmpp_domain(&chat_key)?;
        if !validate_muc_or_self_from(
            &msg.from,
            &room_id,
            None,
            self_agent_id,
            xmpp_domain,
            stored_domain.as_deref(),
        ) {
            warn!(from = %msg.from, room_id, "Rejecting support line read receipt from untrusted JID");
            return Ok(None);
        }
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
        xmpp_domain: &str,
        msg: &ParsedMessage,
        pinned: bool,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(message_id) = msg.field("message_id") else {
            return Ok(None);
        };
        let chat_type = msg.field("type").unwrap_or("");
        let chat_id = msg.field("chat_id").unwrap_or("");
        let claimed_agent_id = msg.field("agent_id");
        let store = self.lock_store()?;
        let Some(session) = self.load_session_with_store(&store)? else {
            return Ok(None);
        };
        if session.agent_id != self_agent_id {
            return Ok(None);
        }
        let preliminary_domain =
            lookup_event_stored_domain(&store, self_agent_id, chat_type, chat_id)?;
        if !validate_event_sender(
            &msg.from,
            chat_type,
            chat_id,
            claimed_agent_id,
            self_agent_id,
            xmpp_domain,
            preliminary_domain.as_deref(),
        ) {
            warn!(from = %msg.from, chat_type, chat_id, "Rejecting pin change from untrusted sender");
            return Ok(None);
        }
        let allow_global_lookup =
            is_server_from(&msg.from, xmpp_domain, preliminary_domain.as_deref());
        let chat_key = resolve_event_chat_key(
            &store,
            self_agent_id,
            chat_type,
            chat_id,
            message_id,
            allow_global_lookup,
        )?;
        let Some(chat_key) = chat_key else {
            return Ok(None);
        };
        let resolved_domain = store
            .load_chat_xmpp_domain(&chat_key)?
            .or(preliminary_domain);
        if !validate_resolved_chat_key_for_sender(
            &msg.from,
            &chat_key,
            claimed_agent_id,
            self_agent_id,
            xmpp_domain,
            resolved_domain.as_deref(),
        ) {
            warn!(
                from = %msg.from,
                chat_key = %chat_key,
                message_id,
                "Rejecting pin change: sender not authorized for resolved chat"
            );
            return Ok(None);
        }
        if !store.set_message_pinned(&chat_key, message_id, pinned)? {
            return Ok(None);
        }
        Ok(Some((chat_key, message_id.to_string())))
    }

    pub(crate) fn handle_incoming_reaction_change(
        &self,
        self_agent_id: &str,
        xmpp_domain: &str,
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
        let preliminary_domain =
            lookup_event_stored_domain(&store, self_agent_id, chat_type, chat_id)?;
        if !validate_event_sender(
            &msg.from,
            chat_type,
            chat_id,
            Some(agent_id),
            self_agent_id,
            xmpp_domain,
            preliminary_domain.as_deref(),
        ) {
            warn!(
                from = %msg.from,
                chat_type,
                chat_id,
                agent_id,
                "Rejecting reaction change from untrusted sender"
            );
            return Ok(None);
        }
        let allow_global_lookup =
            is_server_from(&msg.from, xmpp_domain, preliminary_domain.as_deref());
        let chat_key = resolve_event_chat_key(
            &store,
            self_agent_id,
            chat_type,
            chat_id,
            message_id,
            allow_global_lookup,
        )?;
        let Some(chat_key) = chat_key else {
            return Ok(None);
        };
        let resolved_domain = store
            .load_chat_xmpp_domain(&chat_key)?
            .or(preliminary_domain);
        if !validate_resolved_chat_key_for_sender(
            &msg.from,
            &chat_key,
            Some(agent_id),
            self_agent_id,
            xmpp_domain,
            resolved_domain.as_deref(),
        ) {
            warn!(
                from = %msg.from,
                chat_key = %chat_key,
                message_id,
                agent_id,
                "Rejecting reaction change: sender not authorized for resolved chat"
            );
            return Ok(None);
        }
        if !store.apply_message_reaction(&chat_key, message_id, agent_id, value)? {
            return Ok(None);
        }
        Ok(Some((chat_key, message_id.to_string())))
    }

}

fn jid_domain(jid: &str) -> Option<&str> {
    let bare = jid.trim().split('/').next().unwrap_or("");
    bare.split_once('@')
        .map(|(_, d)| d.trim())
        .filter(|d| !d.is_empty())
}

fn is_common_two_label_public_suffix(tail_two: &str) -> bool {
    matches!(
        tail_two.to_ascii_lowercase().as_str(),
        "co.uk"
            | "org.uk"
            | "ac.uk"
            | "gov.uk"
            | "com.ru"
            | "org.ru"
            | "net.ru"
            | "pp.ru"
            | "spb.ru"
            | "msk.ru"
            | "gov.ru"
            | "edu.ru"
            | "com.au"
            | "net.au"
            | "org.au"
            | "co.jp"
            | "ne.jp"
            | "or.jp"
            | "com.ua"
            | "org.ua"
            | "net.ua"
            | "com.kz"
            | "com.by"
            | "com.br"
            | "co.il"
            | "co.nz"
            | "co.in"
            | "com.cn"
            | "com.tr"
            | "com.pl"
    )
}

/// Derives the trusted cluster base domain from a sharded XMPP host such as
/// `ru-xmpp5.1c-connect.com` -> `Some("1c-connect.com")`, while guarding
/// against 2-label domains (`xmpp.test`) and common multi-label public suffixes
/// (`sub.co.uk`) so untrusted domains like `evil.com` or `evil-1c-connect.com`
/// are never trusted.
pub(crate) fn trusted_cluster_base_domain(config_domain: &str) -> Option<&str> {
    let trimmed = config_domain.trim().trim_end_matches('.');
    let without_conf = trimmed
        .strip_prefix("conference.")
        .or_else(|| {
            trimmed
                .get(..11)
                .filter(|p| p.eq_ignore_ascii_case("conference."))
                .map(|_| &trimmed[11..])
        })
        .unwrap_or(trimmed);
    let dots: Vec<usize> = without_conf.match_indices('.').map(|(i, _)| i).collect();
    let label_count = dots.len() + 1;
    if label_count < 3 {
        return None;
    }
    let last_two_start = dots[dots.len() - 2] + 1;
    let last_two = &without_conf[last_two_start..];
    if is_common_two_label_public_suffix(last_two) {
        if label_count < 4 {
            return None;
        }
        let last_three_start = dots[dots.len() - 3] + 1;
        Some(&without_conf[last_three_start..])
    } else {
        Some(last_two)
    }
}

pub(crate) fn is_trusted_xmpp_domain(
    candidate: &str,
    config_domain: &str,
    stored_domain: Option<&str>,
) -> bool {
    let cfg = config_domain.trim().trim_end_matches('.');
    if cfg.is_empty() {
        return true;
    }
    let cand = candidate.trim().trim_end_matches('.');
    if cand.is_empty() {
        return false;
    }
    if cand.eq_ignore_ascii_case(cfg) {
        return true;
    }
    if let Some(sd) = stored_domain
        .map(|s| s.trim().trim_end_matches('.'))
        .filter(|s| !s.is_empty())
    {
        if cand.eq_ignore_ascii_case(sd) {
            return true;
        }
    }
    if let Some(base) = trusted_cluster_base_domain(cfg) {
        if cand.eq_ignore_ascii_case(base) {
            return true;
        }
        let cand_lower = cand.to_ascii_lowercase();
        let base_lower = base.to_ascii_lowercase();
        if cand_lower.len() > base_lower.len() + 1
            && cand_lower.ends_with(&base_lower)
            && cand_lower.as_bytes()[cand_lower.len() - base_lower.len() - 1] == b'.'
        {
            return true;
        }
    }
    false
}

fn strip_conference_prefix(domain: &str) -> &str {
    if domain
        .get(..11)
        .is_some_and(|p| p.eq_ignore_ascii_case("conference."))
    {
        &domain[11..]
    } else {
        domain
    }
}

fn is_server_from(from: &str, xmpp_domain: &str, stored_domain: Option<&str>) -> bool {
    let trimmed = from.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains('@') || trimmed.contains('/') {
        return false;
    }
    if xmpp_domain.trim().is_empty() {
        return false;
    }
    let base_candidate = strip_conference_prefix(trimmed);
    is_trusted_xmpp_domain(base_candidate, xmpp_domain, stored_domain)
}

fn from_matches_user_domain(from: &str, xmpp_domain: &str, stored_domain: Option<&str>) -> bool {
    if xmpp_domain.trim().is_empty() {
        return true;
    }
    jid_domain(from).is_some_and(|d| is_trusted_xmpp_domain(d, xmpp_domain, stored_domain))
}

fn from_matches_muc_room(
    from: &str,
    room_id: &str,
    xmpp_domain: &str,
    stored_domain: Option<&str>,
) -> bool {
    if room_id.is_empty() {
        return false;
    }
    let local = parse_jid_localpart(from);
    if !local.eq_ignore_ascii_case(room_id) {
        return false;
    }
    if xmpp_domain.trim().is_empty() {
        return true;
    }
    jid_domain(from).is_some_and(|d| {
        let bare_domain = strip_conference_prefix(d);
        is_trusted_xmpp_domain(bare_domain, xmpp_domain, stored_domain)
    })
}

/// Official 1C-Connect clients join MUC rooms using a session resource such as
/// `desktop-<session_id>` (not a bare `agent_uuid`). When `<author_id>` is
/// omitted on edit/remove stanzas, never mistake session resources for agent IDs.
fn muc_fallback_author_from_resource(from: &str) -> Option<&str> {
    let res = parse_jid_resource(from)?.trim();
    if res.is_empty() {
        return None;
    }
    let lower = res.to_ascii_lowercase();
    if lower.starts_with("desktop-")
        || lower.starts_with("mobile-")
        || lower.starts_with("android-")
        || lower.starts_with("ios-")
        || lower.starts_with("web-")
        || lower.starts_with("mac-")
        || lower.starts_with("linux-")
    {
        return None;
    }
    Some(res)
}

fn validate_muc_or_self_from(
    from: &str,
    room_id: &str,
    expected_author: Option<&str>,
    self_agent_id: &str,
    xmpp_domain: &str,
    stored_domain: Option<&str>,
) -> bool {
    if is_server_from(from, xmpp_domain, stored_domain) {
        return true;
    }
    // Official 1C-Connect clients join MUC rooms with session resource
    // `desktop-<sessionID>` (not bare `agent_uuid`), so the room JID
    // `{room}@conference.{trusted_domain}` is the MUC boundary.
    if from_matches_muc_room(from, room_id, xmpp_domain, stored_domain) {
        return true;
    }
    if from_matches_user_domain(from, xmpp_domain, stored_domain) {
        let local = parse_jid_localpart(from);
        if local == self_agent_id
            && expected_author.is_none_or(|a| a.is_empty() || a == self_agent_id)
        {
            return true;
        }
    }
    false
}

fn lookup_event_stored_domain(
    store: &LocalStore,
    self_agent_id: &str,
    chat_type: &str,
    chat_id: &str,
) -> Result<Option<String>, ConnectError> {
    if chat_id.is_empty() {
        return Ok(None);
    }
    match chat_type.to_ascii_lowercase().as_str() {
        "p2p" => store.find_peer_xmpp_domain(chat_id),
        "group" | "conference" => store.load_chat_xmpp_domain(&format!("conf:{chat_id}")),
        "line" | "service" => {
            if let Some((user_id, service_id)) = chat_id.split_once('-') {
                let ck = line_chat_key(self_agent_id, service_id, user_id);
                return store.load_chat_xmpp_domain(&ck);
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn validate_event_sender(
    from: &str,
    chat_type: &str,
    chat_id: &str,
    claimed_agent_id: Option<&str>,
    self_agent_id: &str,
    xmpp_domain: &str,
    stored_domain: Option<&str>,
) -> bool {
    if is_server_from(from, xmpp_domain, stored_domain) {
        return true;
    }
    if chat_id.is_empty() {
        return false;
    }
    match chat_type.to_ascii_lowercase().as_str() {
        "p2p" => {
            if !from_matches_user_domain(from, xmpp_domain, stored_domain) {
                return false;
            }
            let local = parse_jid_localpart(from);
            if local.is_empty() {
                return false;
            }
            if let Some(agent_id) = claimed_agent_id {
                if !agent_id.is_empty() && local != agent_id {
                    return false;
                }
            }
            local == chat_id || local == self_agent_id
        }
        "group" | "conference" | "line" | "service" => {
            if validate_muc_or_self_from(
                from,
                chat_id,
                claimed_agent_id,
                self_agent_id,
                xmpp_domain,
                stored_domain,
            ) {
                return true;
            }
            // Server-relayed or `type="chat"` pin/reaction stanzas in the
            // support-line protocol can arrive from `<claimed_agent_id>@<trusted_domain>`.
            if from_matches_user_domain(from, xmpp_domain, stored_domain) {
                let local = parse_jid_localpart(from);
                if let Some(claimed) = claimed_agent_id.filter(|a| !a.is_empty()) {
                    if !local.is_empty() && local == claimed {
                        return true;
                    }
                }
            }
            false
        }
        _ => false,
    }
}

fn validate_resolved_chat_key_for_sender(
    from: &str,
    chat_key: &str,
    claimed_agent_id: Option<&str>,
    self_agent_id: &str,
    xmpp_domain: &str,
    stored_domain: Option<&str>,
) -> bool {
    if is_server_from(from, xmpp_domain, stored_domain) {
        return true;
    }
    if let Some(peer_id) = chat_key
        .strip_prefix("p2p:")
        .or_else(|| chat_key.strip_prefix("business:"))
    {
        if peer_id.is_empty() || !from_matches_user_domain(from, xmpp_domain, stored_domain) {
            return false;
        }
        let local = parse_jid_localpart(from);
        if local.is_empty() {
            return false;
        }
        if let Some(agent_id) = claimed_agent_id {
            if !agent_id.is_empty() && local != agent_id {
                return false;
            }
        }
        return local == peer_id || local == self_agent_id;
    }
    if let Some(conf_id) = chat_key.strip_prefix("conf:") {
        if validate_muc_or_self_from(
            from,
            conf_id,
            claimed_agent_id,
            self_agent_id,
            xmpp_domain,
            stored_domain,
        ) {
            return true;
        }
        if from_matches_user_domain(from, xmpp_domain, stored_domain) {
            let local = parse_jid_localpart(from);
            if let Some(claimed) = claimed_agent_id.filter(|a| !a.is_empty()) {
                if !local.is_empty() && local == claimed {
                    return true;
                }
            }
        }
        return false;
    }
    if let Some(rest) = chat_key
        .strip_prefix("line_rec:")
        .or_else(|| chat_key.strip_prefix("line_prov:"))
    {
        if let Some((service_id, user_id)) = rest.split_once(':') {
            if !service_id.is_empty() && !user_id.is_empty() {
                let room_id = format!("{user_id}-{service_id}");
                if validate_muc_or_self_from(
                    from,
                    &room_id,
                    claimed_agent_id,
                    self_agent_id,
                    xmpp_domain,
                    stored_domain,
                ) {
                    return true;
                }
                if from_matches_user_domain(from, xmpp_domain, stored_domain) {
                    let local = parse_jid_localpart(from);
                    if let Some(claimed) = claimed_agent_id.filter(|a| !a.is_empty()) {
                        if !local.is_empty() && local == claimed {
                            return true;
                        }
                    }
                }
            }
        }
        return false;
    }
    false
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
    allow_global_fallback: bool,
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
                if allow_global_fallback {
                    if let Some(by_msg) = store.find_chat_key_for_message_id(message_id)? {
                        return Ok(Some(by_msg));
                    }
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
    if allow_global_fallback {
        store.find_chat_key_for_message_id(message_id)
    } else {
        Ok(None)
    }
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

