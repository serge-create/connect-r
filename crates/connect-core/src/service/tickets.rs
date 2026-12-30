use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;

use crate::api::{md5_bytes_hex, ProgressCallback};
use crate::error::ConnectError;
use crate::models::{ChatKind, CheckFileUploadedRequest};
use crate::tickets::{
    AgentShortResponse, CounterpartShortResponse, CreateTicketRequest, EditTicketRequest,
    LineClientCandidate, TicketAdditionalFieldValue, TicketChannel, TicketDetail, TicketFile,
    TicketFullResponse, TicketHistoryItem, TicketKind, TicketListFilter, TicketResponse,
    TicketStatus, TicketSummary, TicketSystemData, TicketType,
};
use crate::xmpp::{
    encode_service_request_file_deleted, encode_ticket_replica, encode_ticket_replica_edit,
    encode_ticket_replica_read, encode_ticket_replica_remove, encode_ticket_shadowing,
    xmpp_timestamp_to_iso, ParsedMessage, XmppCommand,
};

use super::media::sanitize_path_segment;
use super::{ConnectService, MAX_UPLOAD_FILE_BYTES};

/// Computes the deterministic sanitized target path used when downloading `file`
/// under `dest_dir` (stripping invalid path characters and Unicode BiDi controls).
pub fn expected_ticket_file_path(dest_dir: &Path, file: &TicketFile) -> PathBuf {
    let safe_ticket = sanitize_path_segment(&file.ticket_id, "ticket");
    let safe_file_id = sanitize_path_segment(&file.id, "file");
    let safe_name = sanitize_path_segment(&file.name, "attachment.bin");
    dest_dir
        .join("tickets")
        .join(safe_ticket)
        .join(safe_file_id)
        .join(safe_name)
}

impl ConnectService {
    pub fn load_cached_ticket_system_data(&self) -> Result<TicketSystemData, ConnectError> {
        let session = self.load_saved_session()?;
        let owner_id = session.as_ref().and_then(|s| s.organization_id.as_deref());
        self.lock_store()?.load_ticket_system_data(owner_id)
    }

    pub fn load_cached_tickets(&self) -> Result<Vec<TicketSummary>, ConnectError> {
        self.lock_store()?.load_tickets()
    }

    pub fn load_cached_ticket_detail(
        &self,
        ticket_id: &str,
    ) -> Result<Option<TicketDetail>, ConnectError> {
        let store = self.lock_store()?;
        let Some(summary) = store.load_ticket(ticket_id)? else {
            return Ok(None);
        };
        let history = store.load_ticket_history(ticket_id)?;
        let files = store.load_ticket_files(ticket_id)?;
        Ok(Some(TicketDetail {
            summary,
            history,
            files,
        }))
    }

    pub fn total_unread_tickets(&self) -> Result<i32, ConnectError> {
        self.lock_store()?.total_unread_tickets()
    }

    pub async fn sync_ticket_system_data(
        &self,
        owner_id_override: Option<&str>,
    ) -> Result<TicketSystemData, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let owner_id = owner_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                session
                    .organization_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                session
                    .partner_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                ConnectError::ServerError {
                    status: 400,
                    body: "Не удалось определить owner_id организации для справочников заявок"
                        .to_string(),
                }
            })?
            .to_string();

        let resp = self
            .with_reauth_for(&session, |sess| {
                let owner_id = &owner_id;
                async move {
                    self.api
                        .get_tickets_data(&sess.rest_url, &sess.token, owner_id)
                        .await
                }
            })
            .await?;

        let sys = TicketSystemData {
            channels: resp.channels,
            statuses: resp.statuses,
            kinds: resp.kinds,
            types: resp.types,
        };
        let sys_to_save = sys.clone();
        self.with_store_blocking(move |store| store.save_ticket_system_data(&sys_to_save))
            .await?;
        Ok(sys)
    }

    pub async fn sync_ticket_channel(&self, id: &str) -> Result<TicketChannel, ConnectError> {
        let item = self
            .with_reauth(|sess| async move {
                self.api
                    .get_ticket_channel(&sess.rest_url, &sess.token, id)
                    .await
            })
            .await?;
        let to_save = item.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_channel(&to_save))
            .await?;
        Ok(item)
    }

    pub async fn sync_ticket_kind(&self, id: &str) -> Result<TicketKind, ConnectError> {
        let item = self
            .with_reauth(|sess| async move {
                self.api
                    .get_ticket_kind(&sess.rest_url, &sess.token, id)
                    .await
            })
            .await?;
        let to_save = item.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_kind(&to_save))
            .await?;
        Ok(item)
    }

    pub async fn sync_ticket_status(
        &self,
        id: &str,
        owner_id_override: Option<&str>,
    ) -> Result<TicketStatus, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let owner_id = owner_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                session
                    .organization_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                session
                    .partner_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| ConnectError::ServerError {
                status: 400,
                body: "Не удалось определить owner_id организации".to_string(),
            })?
            .to_string();
        let item = self
            .with_reauth_for(&session, |sess| {
                let owner_id = &owner_id;
                async move {
                    self.api
                        .get_ticket_status(&sess.rest_url, &sess.token, id, owner_id)
                        .await
                }
            })
            .await?;
        let to_save = item.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_status(&to_save))
            .await?;
        Ok(item)
    }

    pub async fn sync_ticket_type(&self, id: &str) -> Result<TicketType, ConnectError> {
        let item = self
            .with_reauth(|sess| async move {
                self.api
                    .get_ticket_type(&sess.rest_url, &sess.token, id)
                    .await
            })
            .await?;
        let to_save = item.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_type(&to_save))
            .await?;
        Ok(item)
    }

    pub async fn sync_ticket_cancel_status(
        &self,
        owner_id_override: Option<&str>,
    ) -> Result<TicketStatus, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let owner_id = owner_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                session
                    .organization_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                session
                    .partner_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| ConnectError::ServerError {
                status: 400,
                body: "Не удалось определить owner_id организации".to_string(),
            })?
            .to_string();
        let item = self
            .with_reauth_for(&session, |sess| {
                let owner_id = &owner_id;
                async move {
                    self.api
                        .get_ticket_cancel_status(&sess.rest_url, &sess.token, owner_id)
                        .await
                }
            })
            .await?;
        let to_save = item.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_status(&to_save))
            .await?;
        Ok(item)
    }

    pub async fn create_ticket(
        &self,
        req: &CreateTicketRequest,
    ) -> Result<TicketDetail, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;

        let mut payload = req.clone();
        if payload.id.trim().is_empty() {
            payload.id = Uuid::new_v4().to_string();
        }
        // Original `TicketDataInteractor.createTicket`: drop empty values and omit key when empty.
        payload.additional_fields = payload.additional_fields.and_then(|fields| {
            let non_empty: Vec<TicketAdditionalFieldValue> = fields
                .into_iter()
                .filter(|f| !f.value.trim().is_empty())
                .collect();
            if non_empty.is_empty() {
                None
            } else {
                Some(non_empty)
            }
        });

        let resp = self
            .with_reauth_for(&session, |sess| {
                let payload = &payload;
                async move {
                    self.api
                        .create_ticket(&sess.rest_url, &sess.token, payload)
                        .await
                }
            })
            .await?;

        let created_id = if resp.id.trim().is_empty() {
            payload.id.clone()
        } else {
            resp.id.clone()
        };
        let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
        let owner_id = session
            .organization_id
            .clone()
            .or_else(|| session.partner_id.clone())
            .unwrap_or_default();
        let author_id = session.agent_id.clone();
        let author_name = session.user_display_name.clone();
        let payload_for_store = payload.clone();
        let created_id_store = created_id.clone();
        let created_number = resp.number.clone();
        let created_tx = resp.transaction_id.clone();

        let fallback_summary = self
            .with_store_blocking(move |store| {
                let sys = store.load_ticket_system_data(None).unwrap_or_default();
                let agents = store.load_agents_map().unwrap_or_default();
                let status = sys.status_by_id(&payload_for_store.status_id);
                let channel_name = sys
                    .channel_by_id(&payload_for_store.channel_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let kind_name = sys
                    .kind_by_id(&payload_for_store.kind_id)
                    .map(|k| k.name.clone())
                    .unwrap_or_default();
                let type_name = sys
                    .type_by_id(&payload_for_store.type_id)
                    .map(|t| t.name.clone())
                    .unwrap_or_default();
                let initiator_name = agents
                    .get(&payload_for_store.initiator_id)
                    .cloned()
                    .unwrap_or_default();
                let executor_name = agents
                    .get(&payload_for_store.executor_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        if payload_for_store.executor_id == author_id {
                            author_name.clone()
                        } else {
                            String::new()
                        }
                    });
                let executor_is_author = payload_for_store.executor_id == author_id;
                let summary = TicketSummary {
                    id: created_id_store,
                    owner_id,
                    transaction_id: created_tx,
                    support_line_id: payload_for_store.line_id,
                    number: created_number,
                    creation_time: now_iso.clone(),
                    update_time: Some(now_iso),
                    channel_id: payload_for_store.channel_id,
                    channel_name,
                    status_id: payload_for_store.status_id,
                    status_name: status.map(|s| s.name.clone()).unwrap_or_default(),
                    status_type: status
                        .map(|s| s.status_type.clone())
                        .unwrap_or_else(|| "NEW".to_string()),
                    kind_id: payload_for_store.kind_id,
                    kind_name,
                    type_id: payload_for_store.type_id,
                    type_name,
                    initiator_id: payload_for_store.initiator_id,
                    initiator_name,
                    counterpart_id: String::new(),
                    counterpart_name: String::new(),
                    executor_id: payload_for_store.executor_id,
                    executor_name,
                    author_id: Some(author_id),
                    author_name: Some(author_name),
                    summary: payload_for_store.summary.unwrap_or_default(),
                    description: payload_for_store.description.unwrap_or_default(),
                    priority: payload_for_store.priority,
                    duration: payload_for_store.duration,
                    deadline: payload_for_store.deadline,
                    result: payload_for_store.result,
                    additional_fields: payload_for_store.additional_fields.unwrap_or_default(),
                    is_subscribed: executor_is_author,
                    has_important_events: false,
                    unread_count: 0,
                    last_read_time: None,
                    subscription_type: Some(
                        if executor_is_author { "full" } else { "none" }.to_string(),
                    ),
                };
                store.upsert_ticket(&summary)?;
                Ok(summary)
            })
            .await?;

        match self.sync_ticket_detail(&created_id).await {
            Ok(detail) => Ok(detail),
            Err(_) => Ok(TicketDetail {
                summary: fallback_summary,
                history: Vec::new(),
                files: Vec::new(),
            }),
        }
    }

    pub async fn fetch_ticket_clients(
        &self,
        query: &str,
        line_id: Option<&str>,
    ) -> Result<Vec<CounterpartShortResponse>, ConnectError> {
        self.with_reauth(|sess| async move {
            self.api
                .get_ticket_clients(&sess.rest_url, &sess.token, query, line_id)
                .await
        })
        .await
    }

    /// Searches client users (initiators) for a given support line by combining
    /// cached `ProvidedSupportLine` chats and cloud search `POST v2/search/provided/line/users/`
    /// (matching original `TicketsFragment.createInitiatorsList`).
    pub async fn search_ticket_initiators(
        &self,
        line_id: &str,
        query: &str,
    ) -> Result<Vec<LineClientCandidate>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let q_lower = query.trim().to_lowercase();
        let line_trimmed = line_id.trim();

        let mut results: Vec<LineClientCandidate> = Vec::new();
        let mut seen_ids: Vec<String> = Vec::new();

        if let Ok(chats) = self.load_cached_chats() {
            for ch in chats {
                if ch.kind != ChatKind::SupportLineProvided {
                    continue;
                }
                if !line_trimmed.is_empty()
                    && ch.line_id.as_deref().unwrap_or("") != line_trimmed
                {
                    continue;
                }
                let client_id = ch
                    .user_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(ch.target_id.trim())
                    .to_string();
                if client_id.is_empty() {
                    continue;
                }
                let matches = q_lower.is_empty()
                    || ch.title.to_lowercase().contains(&q_lower)
                    || ch.subtitle.to_lowercase().contains(&q_lower);
                if !matches || seen_ids.iter().any(|id| id == &client_id) {
                    continue;
                }
                seen_ids.push(client_id.clone());
                results.push(LineClientCandidate {
                    agent_id: client_id,
                    display_name: ch.title,
                    counterpart_id: String::new(),
                    counterpart_name: ch.subtitle,
                    avatar_url: ch.avatar_url,
                });
            }
        }

        if !line_trimmed.is_empty() && (!q_lower.is_empty() || results.is_empty()) {
            let cloud_res = self
                .with_reauth_for(&session, |sess| {
                    let seen_ids = &seen_ids;
                    async move {
                        self.api
                            .search_provided_line_users(
                                &sess.rest_url,
                                &sess.token,
                                line_trimmed,
                                query.trim(),
                                seen_ids,
                                None,
                                30,
                            )
                            .await
                    }
                })
                .await;

            match cloud_res {
                Ok(cloud_users) => {
                    let mut agents_to_save: Vec<(String, String)> = Vec::new();
                    for u in cloud_users {
                        if u.agent_id.is_empty() || seen_ids.iter().any(|id| id == &u.agent_id) {
                            continue;
                        }
                        seen_ids.push(u.agent_id.clone());
                        if !u.display_name.is_empty() {
                            agents_to_save.push((u.agent_id.clone(), u.display_name.clone()));
                        }
                        results.push(u);
                    }
                    if !agents_to_save.is_empty() {
                        let _ = self
                            .with_store_blocking(move |store| {
                                let _ = store.upsert_agents(&agents_to_save);
                                Ok(())
                            })
                            .await;
                    }
                }
                Err(err) => {
                    if results.is_empty() {
                        // Do not swallow auth failures; otherwise fall back to empty list gracefully.
                        if err.is_auth_failure() {
                            return Err(err);
                        }
                    }
                }
            }
        }

        Ok(results)
    }

    pub async fn sync_tickets(
        &self,
        filter: &TicketListFilter,
    ) -> Result<Vec<TicketSummary>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;

        let mut effective_filter = filter.clone();
        if effective_filter.status_ids.is_empty() {
            let sys = self.load_cached_ticket_system_data().unwrap_or_default();
            let active = sys.all_active_status_ids();
            if !active.is_empty() {
                effective_filter.status_ids = active;
            }
        }

        let raw_list = self
            .with_reauth_for(&session, |sess| {
                let effective_filter = &effective_filter;
                async move {
                    self.api
                        .get_tickets(&sess.rest_url, &sess.token, effective_filter)
                        .await
                }
            })
            .await?;

        let mut agents_to_save: Vec<(String, String)> = Vec::new();
        let summaries: Vec<TicketSummary> = raw_list
            .into_iter()
            .map(|r| map_ticket_response(r, &mut agents_to_save))
            .collect();

        let summaries_to_save = summaries.clone();
        self.with_store_blocking(move |store| {
            if !agents_to_save.is_empty() {
                let _ = store.upsert_agents(&agents_to_save);
            }
            store.upsert_tickets(&summaries_to_save)
        })
        .await?;

        Ok(summaries)
    }

    pub async fn sync_my_tickets(
        &self,
        iam: Option<&str>,
        sort: crate::tickets::TicketsSort,
        limit: Option<i32>,
    ) -> Result<Vec<TicketSummary>, ConnectError> {
        let raw_list = self
            .with_reauth(|sess| async move {
                self.api
                    .get_tickets_my(&sess.rest_url, &sess.token, iam, sort, limit)
                    .await
            })
            .await?;

        let mut agents_to_save: Vec<(String, String)> = Vec::new();
        let summaries: Vec<TicketSummary> = raw_list
            .into_iter()
            .map(|r| map_ticket_response(r, &mut agents_to_save))
            .collect();

        let summaries_to_save = summaries.clone();
        self.with_store_blocking(move |store| {
            if !agents_to_save.is_empty() {
                let _ = store.upsert_agents(&agents_to_save);
            }
            store.upsert_tickets(&summaries_to_save)
        })
        .await?;

        Ok(summaries)
    }

    pub async fn sync_ticket_detail(&self, ticket_id: &str) -> Result<TicketDetail, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;

        let full = self
            .with_reauth_for(&session, |sess| async move {
                self.api
                    .get_ticket(&sess.rest_url, &sess.token, ticket_id)
                    .await
            })
            .await?;

        let self_agent_id = session.agent_id.clone();
        self.with_store_blocking(move |store| {
            let agents_map = store.load_agents_map().unwrap_or_default();
            let MappedTicketFull {
                summary,
                history,
                files,
                agents: agents_to_save,
            } = map_ticket_full_response(full, &self_agent_id, &agents_map);
            if !agents_to_save.is_empty() {
                let _ = store.upsert_agents(&agents_to_save);
            }
            store.upsert_ticket(&summary)?;
            store.replace_ticket_history(&summary.id, &history)?;
            store.replace_ticket_files(&summary.id, &files)?;
            let stored_files = store.load_ticket_files(&summary.id)?;
            Ok(TicketDetail {
                summary,
                history,
                files: stored_files,
            })
        })
        .await
    }

    pub async fn fetch_ticket_executors(
        &self,
        line_id: Option<&str>,
    ) -> Result<Vec<AgentShortResponse>, ConnectError> {
        let executors = self
            .with_reauth(|sess| async move {
                self.api
                    .get_ticket_executors(&sess.rest_url, &sess.token, line_id)
                    .await
            })
            .await?;

        let agents: Vec<(String, String)> = executors
            .iter()
            .filter(|a| !a.id.is_empty())
            .map(|a| (a.id.clone(), a.display_name()))
            .collect();
        if !agents.is_empty() {
            let _ = self
                .with_store_blocking(move |store| {
                    let _ = store.upsert_agents(&agents);
                    Ok(())
                })
                .await;
        }
        Ok(executors)
    }

    pub async fn edit_ticket(&self, req: &EditTicketRequest) -> Result<TicketDetail, ConnectError> {
        let resp = self
            .with_reauth(|sess| async move {
                self.api
                    .patch_ticket(&sess.rest_url, &sess.token, req)
                    .await
            })
            .await?;

        if !resp.transaction_id.trim().is_empty() {
            let ticket_id = req.id.clone();
            let tx_id = resp.transaction_id.clone();
            let _ = self
                .with_store_blocking(move |store| {
                    let _ = store.update_ticket_transaction(&ticket_id, &tx_id);
                    Ok(())
                })
                .await;
        }

        // Reload full ticket detail so updated fields, status, transaction_id and history are persisted.
        self.sync_ticket_detail(&req.id).await
    }

    pub async fn send_ticket_message(
        &self,
        ticket_id: &str,
        text: &str,
    ) -> Result<Vec<TicketHistoryItem>, ConnectError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(ConnectError::ServerError {
                status: 400,
                body: "Сообщение не может быть пустым".to_string(),
            });
        }
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let domain = session.xmpp_domain.trim();
        if domain.is_empty() || session.agent_id.trim().is_empty() {
            return Err(ConnectError::Network(
                "XMPP не настроен для отправки сообщения в заявку".to_string(),
            ));
        }
        let to_jid = format!("{}@{domain}", session.agent_id.trim());
        let msg_id = Uuid::new_v4().to_string();
        let xml = encode_ticket_replica(
            &to_jid,
            &msg_id,
            &msg_id,
            &session.agent_id,
            ticket_id,
            trimmed,
        );
        self.send_xmpp_stanza_with_ack(xml, Some(msg_id.clone()))
            .await?;

        let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
        let item = TicketHistoryItem {
            entry_key: msg_id.clone(),
            ticket_id: ticket_id.to_string(),
            author_id: session.agent_id.clone(),
            author_name: session.user_display_name.clone(),
            item_type: "MESSAGE".to_string(),
            changed_field: None,
            change_time: now_iso,
            old_value: None,
            new_value: Some(trimmed.to_string()),
            transaction_id: None,
            message_id: Some(msg_id),
            is_outgoing: true,
            is_edited: false,
            is_deleted: false,
        };
        let tid = ticket_id.to_string();
        self.with_store_blocking(move |store| {
            store.upsert_ticket_message(&item)?;
            store.load_ticket_history(&tid)
        })
        .await
    }

    pub async fn edit_ticket_message(
        &self,
        ticket_id: &str,
        message_id: &str,
        new_text: &str,
    ) -> Result<Vec<TicketHistoryItem>, ConnectError> {
        let trimmed = new_text.trim();
        if trimmed.is_empty() {
            return Err(ConnectError::ServerError {
                status: 400,
                body: "Текст сообщения не может быть пустым".to_string(),
            });
        }
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let domain = session.xmpp_domain.trim();
        if domain.is_empty() {
            return Err(ConnectError::Network("XMPP не настроен".to_string()));
        }
        let to_jid = format!("{}@{domain}", session.agent_id.trim());
        let stanza_id = Uuid::new_v4().to_string();
        let xml = encode_ticket_replica_edit(
            &to_jid,
            &stanza_id,
            message_id,
            &session.agent_id,
            ticket_id,
            trimmed,
        );
        self.send_xmpp_stanza_with_ack(xml, Some(stanza_id)).await?;
        let tid = ticket_id.to_string();
        let mid = message_id.to_string();
        let trimmed_owned = trimmed.to_string();
        self.with_store_blocking(move |store| {
            store.edit_ticket_message(&tid, &mid, &trimmed_owned)?;
            store.load_ticket_history(&tid)
        })
        .await
    }

    pub async fn delete_ticket_message(
        &self,
        ticket_id: &str,
        message_id: &str,
    ) -> Result<Vec<TicketHistoryItem>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let domain = session.xmpp_domain.trim();
        if domain.is_empty() {
            return Err(ConnectError::Network("XMPP не настроен".to_string()));
        }
        let to_jid = format!("{}@{domain}", session.agent_id.trim());
        let stanza_id = Uuid::new_v4().to_string();
        let xml = encode_ticket_replica_remove(
            &to_jid,
            &stanza_id,
            message_id,
            &session.agent_id,
            ticket_id,
        );
        self.send_xmpp_stanza_with_ack(xml, Some(stanza_id)).await?;
        let tid = ticket_id.to_string();
        let mid = message_id.to_string();
        self.with_store_blocking(move |store| {
            store.remove_ticket_message(&tid, &mid)?;
            store.load_ticket_history(&tid)
        })
        .await
    }

    pub fn mark_ticket_read(&self, ticket_id: &str) -> Result<(), ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let at_time = Utc::now().format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string();
        {
            let store = self.lock_store()?;
            store.mark_ticket_read(ticket_id, &at_time)?;
        }
        let domain = session.xmpp_domain.trim();
        if !domain.is_empty() && !session.agent_id.trim().is_empty() {
            let to_jid = format!("{}@{domain}", session.agent_id.trim());
            let stanza_id = Uuid::new_v4().to_string();
            let xml = encode_ticket_replica_read(
                &to_jid,
                &stanza_id,
                &session.agent_id,
                ticket_id,
                &at_time,
            );
            let _ = self.send_xmpp_command(XmppCommand::SendStanza {
                xml,
                stanza_id: Some(stanza_id),
                ack_tx: None,
            });
        }
        Ok(())
    }

    pub fn set_ticket_shadowing(
        &self,
        ticket_id: &str,
        is_subscribed: bool,
        subscription_type: &str,
    ) -> Result<(), ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let domain = session.xmpp_domain.trim();
        if domain.is_empty() || session.agent_id.trim().is_empty() {
            return Err(ConnectError::Network("XMPP не подключён".to_string()));
        }
        let to_jid = format!("{}@{domain}", session.agent_id.trim());
        let stanza_id = Uuid::new_v4().to_string();
        let xml = encode_ticket_shadowing(
            &to_jid,
            &stanza_id,
            &session.agent_id,
            ticket_id,
            is_subscribed,
            subscription_type,
        );
        self.send_xmpp_command(XmppCommand::SendStanza {
            xml,
            stanza_id: Some(stanza_id),
            ack_tx: None,
        })?;
        let store = self.lock_store()?;
        store.update_ticket_shadowing(ticket_id, is_subscribed, Some(subscription_type))?;
        Ok(())
    }

    pub async fn download_ticket_file(
        &self,
        file: &TicketFile,
        dest_dir: &Path,
        progress: Option<ProgressCallback>,
    ) -> Result<PathBuf, ConnectError> {
        self.download_ticket_file_with_limit(file, dest_dir, MAX_UPLOAD_FILE_BYTES, progress)
            .await
    }

    /// Streams a ticket file directly to its deterministic sanitized path under
    /// `dest_dir`, enforcing an explicit `max_bytes` ceiling (capped at [`MAX_UPLOAD_FILE_BYTES`]).
    pub async fn download_ticket_file_with_limit(
        &self,
        file: &TicketFile,
        dest_dir: &Path,
        max_bytes: u64,
        progress: Option<ProgressCallback>,
    ) -> Result<PathBuf, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        if session.fs_url.trim().is_empty() {
            return Err(ConnectError::FilesUnavailable);
        }

        let target_path = expected_ticket_file_path(dest_dir, file);
        if let Some(parent) = target_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ConnectError::File(format!("create_dir_all: {e}")))?;
        }
        let effective_limit = max_bytes.min(MAX_UPLOAD_FILE_BYTES);

        self.with_reauth_for(&session, |sess| {
            let progress = progress.clone();
            let target_path = &target_path;
            async move {
                self.api
                    .download_ticket_file_to_file(
                        &sess.fs_url,
                        &sess.token,
                        &file.id,
                        target_path,
                        Some(effective_limit),
                        progress,
                    )
                    .await
            }
        })
        .await?;

        let ticket_id_for_store = file.ticket_id.clone();
        let file_id = file.id.clone();
        let path_str = target_path.to_string_lossy().to_string();
        let _ = self
            .with_store_blocking(move |store| {
                let _ = store.update_ticket_file_local_path(
                    &ticket_id_for_store,
                    &file_id,
                    &path_str,
                );
                Ok(())
            })
            .await;
        Ok(target_path)
    }

    pub async fn upload_ticket_file(
        &self,
        ticket_id: &str,
        file_path: &Path,
        progress: Option<ProgressCallback>,
    ) -> Result<TicketFile, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        if session.fs_url.trim().is_empty() {
            return Err(ConnectError::FilesUnavailable);
        }

        let meta = tokio::fs::metadata(file_path)
            .await
            .map_err(|e| ConnectError::File(format!("Не удалось открыть файл: {e}")))?;
        let file_size = meta.len();
        if file_size == 0 {
            return Err(ConnectError::File("Файл пустой (0 байт)".to_string()));
        }
        if file_size > MAX_UPLOAD_FILE_BYTES {
            return Err(ConnectError::FileTooLarge);
        }

        let file_name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "attachment.bin".to_string());
        let raw = tokio::fs::read(file_path)
            .await
            .map_err(|e| ConnectError::File(format!("Ошибка чтения файла: {e}")))?;
        let hash = md5_bytes_hex(&raw);
        let file_id = Uuid::new_v4().to_string();

        let check_req = CheckFileUploadedRequest {
            id: file_id.clone(),
            name: file_name.clone(),
            hash: hash.clone(),
            file_type: "binary".to_string(),
            contact_type: Some("line".to_string()),
            to: Some(session.agent_id.clone()),
            line_id: None,
            request_id: Some(ticket_id.to_string()),
            ..Default::default()
        };

        let check_resp = self
            .with_reauth_for(&session, |sess| {
                let check_req = &check_req;
                async move {
                    self.api
                        .check_ticket_file_uploaded(&sess.fs_url, &sess.token, check_req)
                        .await
                }
            })
            .await?;

        let uploaded = if let Some(resp) = check_resp {
            if let Some(ref cb) = progress {
                cb(file_size, Some(file_size));
            }
            resp
        } else {
            let bytes = bytes::Bytes::from(raw);
            self.with_reauth_for(&session, |sess| {
                let bytes = bytes.clone();
                let progress = progress.clone();
                let file_id = &file_id;
                let hash = &hash;
                let file_name = &file_name;
                async move {
                    self.api
                        .upload_ticket_file_with_progress(
                            &sess.fs_url,
                            &sess.token,
                            file_id,
                            hash,
                            file_name,
                            ticket_id,
                            bytes,
                            progress,
                        )
                        .await
                }
            })
            .await?
        };

        let stored_id = if uploaded.file_id.trim().is_empty() {
            file_id
        } else {
            uploaded.file_id
        };
        let ticket_file = TicketFile {
            id: stored_id,
            ticket_id: ticket_id.to_string(),
            author_id: session.agent_id,
            hash,
            name: file_name,
            size: if uploaded.size > 0 {
                uploaded.size
            } else {
                file_size as i64
            },
            uploaded_at: Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string(),
            preview_url: uploaded
                .preview_hi_url
                .filter(|s| !s.trim().is_empty()),
            url: uploaded.url,
            local_path: Some(file_path.to_string_lossy().to_string()),
        };

        let to_save = ticket_file.clone();
        self.with_store_blocking(move |store| store.upsert_ticket_file(&to_save))
            .await?;
        Ok(ticket_file)
    }

    pub async fn delete_ticket_file(
        &self,
        ticket_id: &str,
        file: &TicketFile,
    ) -> Result<Vec<TicketFile>, ConnectError> {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let domain = session.xmpp_domain.trim();
        if domain.is_empty() || session.agent_id.trim().is_empty() {
            return Err(ConnectError::Network(
                "XMPP не настроен для удаления файла заявки".to_string(),
            ));
        }

        let tx_id = self
            .lock_store()?
            .load_ticket(ticket_id)?
            .map(|t| t.transaction_id)
            .unwrap_or_default();
        let author_id = if file.author_id.trim().is_empty() {
            session.agent_id.as_str()
        } else {
            file.author_id.as_str()
        };
        let to_jid = format!("{}@{domain}", session.agent_id.trim());
        let stanza_id = Uuid::new_v4().to_string();
        let xml = encode_service_request_file_deleted(
            &to_jid,
            &stanza_id,
            &file.id,
            ticket_id,
            &tx_id,
            author_id,
            &file.hash,
            &file.name,
            file.size,
            &file.url,
        );
        self.send_xmpp_stanza_with_ack(xml, Some(stanza_id)).await?;

        let tid = ticket_id.to_string();
        let fid = file.id.clone();
        self.with_store_blocking(move |store| {
            store.delete_ticket_file(&tid, &fid)?;
            store.load_ticket_files(&tid)
        })
        .await
    }

    pub fn resolve_agent_display_name(&self, agent_id: &str) -> String {
        if agent_id.trim().is_empty() {
            return String::new();
        }
        if let Ok(store) = self.lock_store() {
            if let Ok(map) = store.load_agents_map() {
                if let Some(name) = map.get(agent_id) {
                    if !name.trim().is_empty() {
                        return name.clone();
                    }
                }
            }
        }
        agent_id.chars().take(8).collect()
    }

    // ------------------------------------------------------------------------
    // Incoming XMPP ticket handlers
    // ------------------------------------------------------------------------

    pub fn handle_incoming_ticket_replica(
        &self,
        self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, TicketHistoryItem)>, ConnectError> {
        let Some(ticket_id) = msg.field("ticket_id") else {
            return Ok(None);
        };
        let Some(message_id) = msg.field("uid") else {
            return Ok(None);
        };
        let author_id = msg.field("author_id").unwrap_or("").to_string();
        let text = msg.body.clone().unwrap_or_default();
        let time_iso = xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref());

        let store = self.lock_store()?;
        let agents = store.load_agents_map().unwrap_or_default();
        let author_name = agents
            .get(&author_id)
            .cloned()
            .unwrap_or_else(|| author_id.chars().take(8).collect());
        let item = TicketHistoryItem {
            entry_key: message_id.to_string(),
            ticket_id: ticket_id.to_string(),
            author_id: author_id.clone(),
            author_name,
            item_type: "MESSAGE".to_string(),
            changed_field: None,
            change_time: time_iso,
            old_value: None,
            new_value: Some(text),
            transaction_id: None,
            message_id: Some(message_id.to_string()),
            is_outgoing: author_id == self_agent_id,
            is_edited: false,
            is_deleted: false,
        };
        store.upsert_ticket_message(&item)?;

        if let Some(unread) = msg.field("unread_count").and_then(|s| s.parse::<i32>().ok()) {
            let is_sub = msg.field("is_subscribed") == Some("true");
            let has_imp = msg.field("has_important_events") == Some("true");
            let sub_type = msg.field("subscription_type");
            let _ = store.update_ticket_unread(ticket_id, unread, is_sub, has_imp, sub_type);
        }

        Ok(Some((ticket_id.to_string(), item)))
    }

    pub fn handle_incoming_ticket_replica_edit(
        &self,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String, String)>, ConnectError> {
        let Some(ticket_id) = msg.field("ticket_id") else {
            return Ok(None);
        };
        let Some(message_id) = msg.field("uid") else {
            return Ok(None);
        };
        let text = msg.body.clone().unwrap_or_default();
        let store = self.lock_store()?;
        store.edit_ticket_message(ticket_id, message_id, &text)?;
        Ok(Some((ticket_id.to_string(), message_id.to_string(), text)))
    }

    pub fn handle_incoming_ticket_replica_remove(
        &self,
        msg: &ParsedMessage,
    ) -> Result<Option<(String, String)>, ConnectError> {
        let Some(ticket_id) = msg.field("ticket_id") else {
            return Ok(None);
        };
        let Some(message_id) = msg.field("uid") else {
            return Ok(None);
        };
        let store = self.lock_store()?;
        store.remove_ticket_message(ticket_id, message_id)?;
        Ok(Some((ticket_id.to_string(), message_id.to_string())))
    }

    pub fn handle_incoming_ticket_read(
        &self,
        msg: &ParsedMessage,
    ) -> Result<Option<String>, ConnectError> {
        let Some(ticket_id) = msg.field("ticket_id") else {
            return Ok(None);
        };
        let at_time = msg
            .field("at")
            .map(str::to_string)
            .unwrap_or_else(|| Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string());
        let store = self.lock_store()?;
        store.mark_ticket_read(ticket_id, &at_time)?;
        Ok(Some(ticket_id.to_string()))
    }

    pub fn handle_incoming_ticket_shadowing(
        &self,
        msg: &ParsedMessage,
    ) -> Result<Option<String>, ConnectError> {
        let Some(ticket_id) = msg.field("ticket_id") else {
            return Ok(None);
        };
        let is_enabled = msg.field("is_enabled") == Some("true");
        let sub_type = msg.field("subscription_type");
        let store = self.lock_store()?;
        store.update_ticket_shadowing(ticket_id, is_enabled, sub_type)?;
        Ok(Some(ticket_id.to_string()))
    }

    pub fn handle_incoming_ticket_upsert(
        &self,
        _self_agent_id: &str,
        msg: &ParsedMessage,
    ) -> Result<Option<String>, ConnectError> {
        let Some(ticket_id) = msg.field("service_request_id") else {
            return Ok(None);
        };
        let mut store = self.lock_store()?;
        let existing = store.load_ticket(ticket_id)?;
        let sys = store.load_ticket_system_data(None).unwrap_or_default();
        let agents = store.load_agents_map().unwrap_or_default();

        let status_id = msg
            .field("status_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.status_id.clone()))
            .unwrap_or_default();
        let status_name = msg
            .field("status_name")
            .map(str::to_string)
            .or_else(|| sys.status_by_id(&status_id).map(|s| s.name.clone()))
            .or_else(|| existing.as_ref().map(|e| e.status_name.clone()))
            .unwrap_or_default();
        let status_type = msg
            .field("status_type")
            .map(str::to_string)
            .or_else(|| sys.status_by_id(&status_id).map(|s| s.status_type.clone()))
            .or_else(|| existing.as_ref().map(|e| e.status_type.clone()))
            .unwrap_or_default();

        let channel_id = msg
            .field("channel_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.channel_id.clone()))
            .unwrap_or_default();
        let channel_name = sys
            .channel_by_id(&channel_id)
            .map(|c| c.name.clone())
            .or_else(|| existing.as_ref().map(|e| e.channel_name.clone()))
            .unwrap_or_default();

        let kind_id = msg
            .field("service_kind_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.kind_id.clone()))
            .unwrap_or_default();
        let kind_name = sys
            .kind_by_id(&kind_id)
            .map(|k| k.name.clone())
            .or_else(|| existing.as_ref().map(|e| e.kind_name.clone()))
            .unwrap_or_default();

        let type_id = msg
            .field("service_request_type_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.type_id.clone()))
            .unwrap_or_default();
        let type_name = sys
            .type_by_id(&type_id)
            .map(|t| t.name.clone())
            .or_else(|| existing.as_ref().map(|e| e.type_name.clone()))
            .unwrap_or_default();

        let initiator_id = msg
            .field("initiator_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.initiator_id.clone()))
            .unwrap_or_default();
        let initiator_name = agents
            .get(&initiator_id)
            .cloned()
            .or_else(|| existing.as_ref().map(|e| e.initiator_name.clone()))
            .unwrap_or_else(|| initiator_id.chars().take(8).collect());

        let executor_id = msg
            .field("executor_id")
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.executor_id.clone()))
            .unwrap_or_default();
        let executor_name = agents
            .get(&executor_id)
            .cloned()
            .or_else(|| existing.as_ref().map(|e| e.executor_name.clone()))
            .unwrap_or_else(|| executor_id.chars().take(8).collect());

        let mut additional_fields = Vec::new();
        for idx in 1..=5 {
            let key = format!("field{idx}");
            if let Some(val) = msg.field(&key) {
                additional_fields.push(TicketAdditionalFieldValue {
                    id: key,
                    value: val.to_string(),
                });
            }
        }
        if additional_fields.is_empty() {
            if let Some(ref ex) = existing {
                additional_fields = ex.additional_fields.clone();
            }
        }

        let summary = TicketSummary {
            id: ticket_id.to_string(),
            owner_id: msg
                .field("owner_id")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.owner_id.clone()))
                .unwrap_or_default(),
            transaction_id: msg
                .field("transaction_id")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.transaction_id.clone()))
                .unwrap_or_default(),
            support_line_id: msg
                .field("support_line_kind_id")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.support_line_id.clone()))
                .unwrap_or_default(),
            number: msg
                .field("number")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.number.clone()))
                .unwrap_or_default(),
            creation_time: msg
                .field("created_at")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.creation_time.clone()))
                .unwrap_or_else(|| xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref())),
            update_time: msg
                .field("updated_at")
                .map(str::to_string)
                .or_else(|| existing.as_ref().and_then(|e| e.update_time.clone())),
            channel_id,
            channel_name,
            status_id,
            status_name,
            status_type,
            kind_id,
            kind_name,
            type_id,
            type_name,
            initiator_id,
            initiator_name,
            counterpart_id: msg
                .field("initiator_counterpart_id")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.counterpart_id.clone()))
                .unwrap_or_default(),
            counterpart_name: existing
                .as_ref()
                .map(|e| e.counterpart_name.clone())
                .unwrap_or_default(),
            executor_id,
            executor_name,
            author_id: msg
                .field("author_id")
                .or_else(|| msg.field("creator_id"))
                .map(str::to_string)
                .or_else(|| existing.as_ref().and_then(|e| e.author_id.clone())),
            author_name: existing.as_ref().and_then(|e| e.author_name.clone()),
            summary: match msg.fields.get("summary") {
                Some(raw) => raw.trim().to_string(),
                None => existing
                    .as_ref()
                    .map(|e| e.summary.clone())
                    .unwrap_or_default(),
            },
            description: match msg.fields.get("description") {
                Some(raw) => raw.trim().to_string(),
                None => existing
                    .as_ref()
                    .map(|e| e.description.clone())
                    .unwrap_or_default(),
            },
            priority: msg
                .field("priority")
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.priority.clone()))
                .unwrap_or_else(|| "STANDARD".to_string()),
            duration: msg
                .field("duration")
                .and_then(|s| s.parse::<i64>().ok())
                .or_else(|| existing.as_ref().map(|e| e.duration))
                .unwrap_or(0),
            deadline: match msg.fields.get("deadline") {
                Some(raw) => {
                    let t = raw.trim();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t.to_string())
                    }
                }
                None => existing.as_ref().and_then(|e| e.deadline.clone()),
            },
            result: match msg.fields.get("result") {
                Some(raw) => {
                    let t = raw.trim();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t.to_string())
                    }
                }
                None => existing.as_ref().and_then(|e| e.result.clone()),
            },
            additional_fields,
            is_subscribed: msg
                .field("is_subscribed")
                .map(|s| s == "true")
                .or_else(|| existing.as_ref().map(|e| e.is_subscribed))
                .unwrap_or(false),
            has_important_events: msg
                .field("has_important_events")
                .map(|s| s == "true")
                .or_else(|| existing.as_ref().map(|e| e.has_important_events))
                .unwrap_or(false),
            unread_count: msg
                .field("unread_count")
                .and_then(|s| s.parse::<i32>().ok())
                .or_else(|| existing.as_ref().map(|e| e.unread_count))
                .unwrap_or(0),
            last_read_time: msg
                .field("last_read_time")
                .map(str::to_string)
                .or_else(|| existing.as_ref().and_then(|e| e.last_read_time.clone())),
            subscription_type: msg
                .field("subscription_type")
                .map(str::to_string)
                .or_else(|| existing.as_ref().and_then(|e| e.subscription_type.clone())),
        };

        store.upsert_ticket(&summary)?;
        Ok(Some(ticket_id.to_string()))
    }

    pub fn handle_incoming_ticket_file_event(
        &self,
        msg: &ParsedMessage,
        subtype: &str,
    ) -> Result<Option<String>, ConnectError> {
        let Some(ticket_id) = msg.field("service_request_id") else {
            return Ok(None);
        };
        let Some(file_id) = msg.field("uid") else {
            return Ok(None);
        };
        let mut store = self.lock_store()?;
        if let Some(tx_id) = msg.field("transaction_id") {
            let _ = store.update_ticket_transaction(ticket_id, tx_id);
        }
        if msg.field("unread_count").is_some()
            || msg.field("is_subscribed").is_some()
            || msg.field("has_important_events").is_some()
            || msg.field("subscription_type").is_some()
        {
            if let Ok(Some(mut existing)) = store.load_ticket(ticket_id) {
                if let Some(u) = msg.field("unread_count").and_then(|v| v.parse::<i32>().ok()) {
                    existing.unread_count = u;
                }
                if let Some(s) = msg.field("is_subscribed") {
                    existing.is_subscribed = s.eq_ignore_ascii_case("true") || s == "1";
                }
                if let Some(h) = msg.field("has_important_events") {
                    existing.has_important_events = h.eq_ignore_ascii_case("true") || h == "1";
                }
                if let Some(st) = msg.field("subscription_type") {
                    existing.subscription_type = Some(st.to_string());
                }
                let _ = store.upsert_ticket(&existing);
            }
        }
        match subtype {
            "add" => {
                let file = TicketFile {
                    id: file_id.to_string(),
                    ticket_id: ticket_id.to_string(),
                    author_id: msg.field("author_id").unwrap_or("").to_string(),
                    hash: msg.field("hash").unwrap_or("").to_string(),
                    name: msg.field("file_name").unwrap_or("file").to_string(),
                    size: msg
                        .field("filesize")
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0),
                    uploaded_at: xmpp_timestamp_to_iso(msg.ext_timestamp.as_deref()),
                    preview_url: msg.field("preview_link_hi").map(str::to_string),
                    url: msg.field("file_url").unwrap_or("").to_string(),
                    local_path: None,
                };
                store.upsert_ticket_file(&file)?;
            }
            "deleted" | "expire" => {
                let _ = store.delete_ticket_file(ticket_id, file_id);
            }
            _ => {}
        }
        Ok(Some(ticket_id.to_string()))
    }

    pub fn handle_incoming_ticket_dictionary_event(
        &self,
        ext_type: &str,
        ext_subtype: &str,
        msg: &ParsedMessage,
    ) -> Result<bool, ConnectError> {
        let store = self.lock_store()?;
        match (ext_type, ext_subtype) {
            ("service-request-status", "add" | "update") => {
                let Some(id) = msg.field("service_request_status_id") else {
                    return Ok(false);
                };
                let existing = store
                    .load_ticket_system_data(None)
                    .ok()
                    .and_then(|sys| sys.status_by_id(id).cloned());
                // Original `TicketsRepository` / `TicketStatusesDataQueries.forceUpsertMetadata`:
                // `add` stanza has no `<next_statuses>` so duplicate `add` must preserve existing
                // transitions; `update` overwrites `next_statuses` / `next_statuses_for_initiator`
                // verbatim (including clearing to `[]`).
                let (next_statuses, next_receiver) = if ext_subtype == "add" {
                    let parsed_next = msg.field_values("next_statuses");
                    let parsed_rec = msg.field_values("next_statuses_for_initiator");
                    (
                        if parsed_next.is_empty() {
                            existing
                                .as_ref()
                                .map(|s| s.next_statuses.clone())
                                .unwrap_or_default()
                        } else {
                            parsed_next
                        },
                        if parsed_rec.is_empty() {
                            existing
                                .as_ref()
                                .map(|s| s.next_statuses_for_receiver.clone())
                                .unwrap_or_default()
                        } else {
                            parsed_rec
                        },
                    )
                } else {
                    (
                        msg.field_values("next_statuses"),
                        msg.field_values("next_statuses_for_initiator"),
                    )
                };
                let status = TicketStatus {
                    id: id.to_string(),
                    owner_id: msg
                        .field("owner_id")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|s| s.owner_id.clone()))
                        .unwrap_or_default(),
                    name: msg
                        .field("name")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|s| s.name.clone()))
                        .unwrap_or_default(),
                    status_type: msg
                        .field("type")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|s| s.status_type.clone()))
                        .unwrap_or_default(),
                    next_statuses,
                    next_statuses_for_receiver: next_receiver,
                    is_deleted: false,
                };
                store.upsert_ticket_status(&status)?;
                Ok(true)
            }
            ("service-request-status", "delete") => {
                let Some(id) = msg.field("service_request_status_id") else {
                    return Ok(false);
                };
                store.mark_ticket_status_deleted(id)?;
                Ok(true)
            }
            ("service-kind", "add" | "update") => {
                let Some(id) = msg.field("service_kind_id") else {
                    return Ok(false);
                };
                let existing = store
                    .load_ticket_system_data(None)
                    .ok()
                    .and_then(|sys| sys.kind_by_id(id).cloned());
                let kind = TicketKind {
                    id: id.to_string(),
                    owner_id: msg
                        .field("owner_id")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|k| k.owner_id.clone()))
                        .unwrap_or_default(),
                    name: msg
                        .field("name")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|k| k.name.clone()))
                        .unwrap_or_default(),
                    description: msg
                        .field("description")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().and_then(|k| k.description.clone())),
                    is_deleted: false,
                    types: existing.as_ref().map(|k| k.types.clone()).unwrap_or_default(),
                    lines: existing.as_ref().map(|k| k.lines.clone()).unwrap_or_default(),
                };
                store.upsert_ticket_kind(&kind)?;
                Ok(true)
            }
            ("service-kind", "delete") => {
                let Some(id) = msg.field("service_kind_id") else {
                    return Ok(false);
                };
                store.mark_ticket_kind_deleted(id)?;
                Ok(true)
            }
            ("service-request-type", "add" | "update") => {
                let Some(id) = msg.field("service_request_type_id") else {
                    return Ok(false);
                };
                let existing = store
                    .load_ticket_system_data(None)
                    .ok()
                    .and_then(|sys| sys.type_by_id(id).cloned());
                let ttype = TicketType {
                    id: id.to_string(),
                    owner_id: msg
                        .field("owner_id")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|t| t.owner_id.clone()))
                        .unwrap_or_default(),
                    name: msg
                        .field("name")
                        .map(str::to_string)
                        .or_else(|| existing.as_ref().map(|t| t.name.clone()))
                        .unwrap_or_default(),
                    additional_fields: msg.additional_fields_params.clone(),
                    is_deleted: false,
                };
                store.upsert_ticket_type(&ttype)?;
                Ok(true)
            }
            ("service-request-type", "delete") => {
                let Some(id) = msg.field("service_request_type_id") else {
                    return Ok(false);
                };
                store.mark_ticket_type_deleted(id)?;
                Ok(true)
            }
            ("service-kind-in-support-line-kind", "add" | "delete") => {
                let Some(kind_id) = msg.field("service_kind_id") else {
                    return Ok(false);
                };
                let Some(line_id) = msg.field("support_line_kind_id") else {
                    return Ok(false);
                };
                store.update_ticket_kind_link(
                    kind_id,
                    "line_ids_json",
                    line_id,
                    ext_subtype == "add",
                )
            }
            ("service-request-type-in-service-kind", "add" | "delete") => {
                let Some(kind_id) = msg.field("service_kind_id") else {
                    return Ok(false);
                };
                let Some(type_id) = msg.field("service_request_type_id") else {
                    return Ok(false);
                };
                store.update_ticket_kind_link(
                    kind_id,
                    "type_ids_json",
                    type_id,
                    ext_subtype == "add",
                )
            }
            _ => Ok(false),
        }
    }
}

fn map_ticket_response(
    r: TicketResponse,
    agents_out: &mut Vec<(String, String)>,
) -> TicketSummary {
    let channel = r.channel.unwrap_or_default();
    let status = r.status.unwrap_or_default();
    let kind = r.kind.unwrap_or_default();
    let ttype = r.ticket_type.or(r.type_).unwrap_or_default();
    let initiator = r.initiator.unwrap_or_default();
    let counterpart = r.counterpart_initiator.unwrap_or_default();
    let executor = r.executor.unwrap_or_default();

    let initiator_name = initiator.display_name();
    if !initiator.id.is_empty() && !initiator_name.is_empty() {
        agents_out.push((initiator.id.clone(), initiator_name.clone()));
    }
    let executor_name = executor.display_name();
    if !executor.id.is_empty() && !executor_name.is_empty() {
        agents_out.push((executor.id.clone(), executor_name.clone()));
    }

    TicketSummary {
        id: r.id,
        owner_id: r.owner_id,
        transaction_id: r.transaction_id,
        support_line_id: r.line_id,
        number: r.number,
        creation_time: r.creation_time,
        update_time: r.update_time,
        channel_id: channel.id,
        channel_name: channel.name,
        status_id: status.id,
        status_name: status.name,
        status_type: status.status_type,
        kind_id: kind.id,
        kind_name: kind.name,
        type_id: ttype.id,
        type_name: ttype.name,
        initiator_id: initiator.id,
        initiator_name,
        counterpart_id: counterpart.id.clone(),
        counterpart_name: counterpart.display_name(),
        executor_id: executor.id,
        executor_name,
        author_id: None,
        author_name: None,
        summary: r.summary.unwrap_or_default(),
        description: r.description.unwrap_or_default(),
        priority: r.priority.unwrap_or_else(|| "STANDARD".to_string()),
        duration: r.duration,
        deadline: r.deadline,
        result: None,
        additional_fields: Vec::new(),
        is_subscribed: r.is_subscribed,
        has_important_events: r.has_important_events,
        unread_count: r.unread_count,
        last_read_time: r.last_read_time,
        subscription_type: r.subscription_type,
    }
}

struct MappedTicketFull {
    summary: TicketSummary,
    history: Vec<TicketHistoryItem>,
    files: Vec<TicketFile>,
    agents: Vec<(String, String)>,
}

fn map_ticket_full_response(
    r: TicketFullResponse,
    self_agent_id: &str,
    known_agents: &HashMap<String, String>,
) -> MappedTicketFull {
    let mut agents_out = Vec::new();
    let mut local_agents = known_agents.clone();

    let channel = r.channel.unwrap_or_default();
    let status = r.status.unwrap_or_default();
    let kind = r.kind.unwrap_or_default();
    let ttype = r.ticket_type.unwrap_or_default();
    let initiator = r.initiator.unwrap_or_default();
    let counterpart = r.counterpart_initiator.unwrap_or_default();
    let executor = r.executor.unwrap_or_default();

    let initiator_name = initiator.display_name();
    if !initiator.id.is_empty() && !initiator_name.is_empty() {
        agents_out.push((initiator.id.clone(), initiator_name.clone()));
        local_agents.insert(initiator.id.clone(), initiator_name.clone());
    }
    let executor_name = executor.display_name();
    if !executor.id.is_empty() && !executor_name.is_empty() {
        agents_out.push((executor.id.clone(), executor_name.clone()));
        local_agents.insert(executor.id.clone(), executor_name.clone());
    }
    let (author_id, author_name) = match r.author {
        Some(a) if !a.id.is_empty() => {
            let name = a.display_name();
            agents_out.push((a.id.clone(), name.clone()));
            local_agents.insert(a.id.clone(), name.clone());
            (Some(a.id), Some(name))
        }
        _ => (None, None),
    };

    let ticket_id = r.id.clone();
    let history: Vec<TicketHistoryItem> = r
        .history
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(idx, h)| {
            let author_id = h.author_id.unwrap_or_default();
            let author_name = local_agents
                .get(&author_id)
                .cloned()
                .unwrap_or_else(|| author_id.chars().take(8).collect());
            let item_type = h.item_type.unwrap_or_else(|| "TEXT".to_string());
            let entry_key = h
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "{}:{}:{idx:04}",
                        h.change_time,
                        h.transaction_id.as_deref().unwrap_or(&item_type)
                    )
                });
            let is_outgoing = !self_agent_id.is_empty() && author_id == self_agent_id;
            TicketHistoryItem {
                entry_key,
                ticket_id: ticket_id.clone(),
                author_id,
                author_name,
                item_type,
                changed_field: h.changed_field,
                change_time: h.change_time,
                old_value: h.old_value,
                new_value: h.new_value,
                transaction_id: h.transaction_id,
                message_id: h.id,
                is_outgoing,
                is_edited: false,
                is_deleted: false,
            }
        })
        .collect();

    let files: Vec<TicketFile> = r
        .files
        .unwrap_or_default()
        .into_iter()
        .map(|f| TicketFile {
            id: f.id,
            ticket_id: ticket_id.clone(),
            author_id: f.author_id,
            hash: f.hash,
            name: f.name,
            size: f.size,
            uploaded_at: f.uploaded_at,
            preview_url: f.preview_url,
            url: f.url,
            local_path: None,
        })
        .collect();

    let summary = TicketSummary {
        id: ticket_id,
        owner_id: r.owner_id,
        transaction_id: r.transaction_id,
        support_line_id: r.line_id,
        number: r.number,
        creation_time: r.creation_time,
        update_time: r.update_time,
        channel_id: channel.id,
        channel_name: channel.name,
        status_id: status.id,
        status_name: status.name,
        status_type: status.status_type,
        kind_id: kind.id,
        kind_name: kind.name,
        type_id: ttype.id,
        type_name: ttype.name,
        initiator_id: initiator.id,
        initiator_name,
        counterpart_id: counterpart.id.clone(),
        counterpart_name: counterpart.display_name(),
        executor_id: executor.id,
        executor_name,
        author_id,
        author_name,
        summary: r.summary.unwrap_or_default(),
        description: r.description.unwrap_or_default(),
        priority: r.priority.unwrap_or_else(|| "STANDARD".to_string()),
        duration: r.duration,
        deadline: r.deadline,
        result: r.result,
        additional_fields: r.additional_fields.unwrap_or_default(),
        is_subscribed: r.is_subscribed,
        has_important_events: r.has_important_events,
        unread_count: r.unread_count,
        last_read_time: r.last_read_time,
        subscription_type: r.subscription_type,
    };

    MappedTicketFull {
        summary,
        history,
        files,
        agents: agents_out,
    }
}

