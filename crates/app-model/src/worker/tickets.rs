use std::path::PathBuf;
use std::sync::Arc;
use connect_core::{ChatKind, ProgressCallback, TicketListFilter, TicketSummary, TicketsSort};
use tracing::{info, warn};
use crate::events::AppEvent;
use crate::state::{
    build_ticket_detail_vm, build_ticket_summary_vm, build_ticket_system_options_vm,
    default_connect_channel, default_new_status, ticket_involves_agent, ticket_kinds_for_line,
    ticket_matches_home, ticket_types_for_kind, HomeTicketsFilter, TicketCreateDefaultsVm,
    TicketCreateDraft, TicketEditDraft, TicketFilterQuery, TicketOptionVm, TicketStatusPreset,
};

use super::WorkerState;

impl WorkerState {
    pub(super) fn load_and_emit_ticket_system_data(&mut self) {
        if let Ok(sys) = self.service.load_cached_ticket_system_data() {
            self.ticket_system_data = sys;
            (self.sink)(AppEvent::TicketSystemDataUpdated(build_ticket_system_options_vm(
                &self.ticket_system_data,
            )));
        }
    }

    pub(super) async fn cmd_load_tickets(&mut self, query: TicketFilterQuery) {
        self.load_and_emit_ticket_system_data();
        if let Ok(cached) = self.service.load_cached_tickets() {
            self.tickets = cached;
            self.emit_tickets(&query);
        }
        if let Ok(sys) = self.service.sync_ticket_system_data(None).await {
            self.ticket_system_data = sys;
            (self.sink)(AppEvent::TicketSystemDataUpdated(build_ticket_system_options_vm(
                &self.ticket_system_data,
            )));
        }
        let raw_status_ids = if let Some(sid) = query.status_id.as_deref().filter(|s| !s.is_empty()) {
            vec![sid.to_string()]
        } else {
            match query.status_preset {
                TicketStatusPreset::Open => self.ticket_system_data.open_status_ids(),
                TicketStatusPreset::Closed => self.ticket_system_data.closed_status_ids(),
                TicketStatusPreset::All => self.ticket_system_data.all_active_status_ids(),
            }
        };
        let status_ids = crate::state::valid_ticket_status_ids(raw_status_ids);
        let filter = TicketListFilter {
            status_ids,
            kind_id: query.kind_id.clone().filter(|s| !s.is_empty()),
            type_id: query.type_id.clone().filter(|s| !s.is_empty()),
            executor_id: query.executor_id.clone().filter(|s| !s.is_empty()),
            priority: query.priority.clone().filter(|s| !s.is_empty()),
            limit: Some(50),
            is_subscribed: query.is_subscribed,
            sort: if query.sort_by_update {
                TicketsSort::Update
            } else {
                TicketsSort::Creation
            },
            query: if query.search.trim().is_empty() {
                None
            } else {
                Some(query.search.trim().to_string())
            },
            ..Default::default()
        };
        info!(
            cached = self.tickets.len(),
            status_ids = filter.status_ids.len(),
            limit = ?filter.limit,
            "Loading tickets"
        );
        let is_unfiltered_all = query.status_preset == TicketStatusPreset::All
            && query.status_id.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.search.trim().is_empty()
            && query.priority.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.channel_id.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.kind_id.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.type_id.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.executor_id.as_deref().map(str::trim).unwrap_or("").is_empty()
            && query.is_subscribed.is_none();
        match self.service.sync_tickets(&filter).await {
            Ok(list) => {
                info!(count = list.len(), "Synced tickets from server");
                if list.is_empty() && is_unfiltered_all && !self.tickets.is_empty() {
                    warn!(
                        cached = self.tickets.len(),
                        "Server returned 0 tickets for unfiltered query; keeping cached tickets"
                    );
                } else {
                    self.tickets = list;
                    self.seed_company_names_from_tickets();
                    self.emit_tickets(&query);
                }
            }
            Err(err) => {
                warn!(error = %err, "sync_tickets failed");
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
                }
            }
        }
    }

    pub(super) fn emit_tickets(&self, query: &TicketFilterQuery) {
        let q = query.search.trim().to_lowercase();
        let mut filtered: Vec<&TicketSummary> = self
            .tickets
            .iter()
            .filter(|t| {
                if let Some(sid) = query.status_id.as_deref().filter(|s| !s.is_empty()) {
                    t.status_id == sid
                } else {
                    match query.status_preset {
                        TicketStatusPreset::Open => !t.is_closed(),
                        TicketStatusPreset::Closed => t.is_closed(),
                        TicketStatusPreset::All => true,
                    }
                }
            })
            .filter(|t| {
                query
                    .priority
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|p| t.priority.eq_ignore_ascii_case(p))
                    .unwrap_or(true)
            })
            .filter(|t| {
                query
                    .channel_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|c| t.channel_id == c)
                    .unwrap_or(true)
            })
            .filter(|t| {
                query
                    .kind_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|k| t.kind_id == k)
                    .unwrap_or(true)
            })
            .filter(|t| {
                query
                    .type_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|ty| t.type_id == ty)
                    .unwrap_or(true)
            })
            .filter(|t| {
                query
                    .is_subscribed
                    .map(|sub| t.is_subscribed == sub)
                    .unwrap_or(true)
            })
            .filter(|t| {
                q.is_empty()
                    || t.summary.to_lowercase().contains(&q)
                    || t.number.to_lowercase().contains(&q)
                    || t.counterpart_name.to_lowercase().contains(&q)
            })
            .collect();
        if query.sort_by_update {
            filtered.sort_by(|a, b| b.effective_update_time().cmp(a.effective_update_time()));
        } else {
            filtered.sort_by(|a, b| b.creation_time.cmp(&a.creation_time));
        }
        let vms = filtered
            .into_iter()
            .map(|t| build_ticket_summary_vm(t, &self.ticket_system_data))
            .collect();
        (self.sink)(AppEvent::TicketsUpdated(vms));
        self.emit_unread_counters();
    }

    pub(super) async fn cmd_load_home_tickets(&mut self, filter: HomeTicketsFilter) {
        self.home_tickets_filter = filter;
        self.load_and_emit_ticket_system_data();

        if self.home_tickets_loaded {
            self.emit_home_tickets();
        } else if let Ok(cached) = self.service.load_cached_tickets() {
            self.home_tickets = cached
                .into_iter()
                .filter(|t| ticket_involves_agent(t, &self.own_agent_id))
                .collect();
            self.emit_home_tickets();
        }

        if self.ticket_system_data.statuses.is_empty() {
            if let Ok(sys) = self.service.sync_ticket_system_data(None).await {
                self.ticket_system_data = sys;
                (self.sink)(AppEvent::TicketSystemDataUpdated(
                    build_ticket_system_options_vm(&self.ticket_system_data),
                ));
            }
        }

        match self
            .service
            .sync_my_tickets(None, TicketsSort::Update, Some(i32::MAX))
            .await
        {
            Ok(list) => {
                info!(count = list.len(), ?filter, "Synced home tickets from server");
                self.home_tickets = list;
                self.home_tickets_loaded = true;
                self.seed_company_names_from_tickets();
                self.emit_home_tickets();
            }
            Err(err) => {
                warn!(error = %err, "sync_my_tickets failed");
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
                }
            }
        }
    }

    fn emit_home_tickets(&self) {
        let mut filtered: Vec<&TicketSummary> = self
            .home_tickets
            .iter()
            .filter(|t| ticket_matches_home(t, &self.own_agent_id, self.home_tickets_filter))
            .collect();
        filtered.sort_by(|a, b| b.effective_update_time().cmp(a.effective_update_time()));
        let vms = filtered
            .into_iter()
            .map(|t| build_ticket_summary_vm(t, &self.ticket_system_data))
            .collect();
        (self.sink)(AppEvent::HomeTicketsUpdated(vms));
        self.emit_unread_counters();
    }

    pub(super) async fn cmd_select_ticket(&mut self, ticket_id: String) {
        self.active_ticket_id = Some(ticket_id.clone());
        let mut line_id: Option<String> = None;
        if let Ok(Some(cached)) = self.service.load_cached_ticket_detail(&ticket_id) {
            if !cached.summary.support_line_id.trim().is_empty() {
                line_id = Some(cached.summary.support_line_id.clone());
            }
            self.ticket_details_cache
                .insert(ticket_id.clone(), cached.clone());
            (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                &cached,
                &self.own_agent_id,
                &self.ticket_system_data,
                &self.entity_names,
            ))));
        }
        if let Ok(detail) = self.service.sync_ticket_detail(&ticket_id).await {
            let _ = self.service.mark_ticket_read(&ticket_id);
            if !detail.summary.support_line_id.trim().is_empty() {
                line_id = Some(detail.summary.support_line_id.clone());
            }
            self.ticket_details_cache
                .insert(ticket_id.clone(), detail.clone());
            (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                &detail,
                &self.own_agent_id,
                &self.ticket_system_data,
                &self.entity_names,
            ))));
            self.spawn_auto_download_ticket_files(&detail.files);
        }
        self.cmd_fetch_ticket_executors(line_id).await;
    }

    pub(super) async fn cmd_fetch_ticket_executors(&mut self, line_id: Option<String>) {
        match self.service.fetch_ticket_executors(line_id.as_deref()).await {
            Ok(list) => {
                let opts: Vec<TicketOptionVm> = list
                    .into_iter()
                    .filter(|a| !a.id.is_empty())
                    .map(|a| {
                        let name = a.display_name();
                        self.entity_names.agents.insert(a.id.clone(), name.clone());
                        TicketOptionVm { id: a.id, label: name }
                    })
                    .collect();
                (self.sink)(AppEvent::TicketExecutorsUpdated(opts));
            }
            Err(err) => {
                warn!(error = %err, "Failed to fetch ticket executors");
                (self.sink)(AppEvent::TicketExecutorsUpdated(Vec::new()));
            }
        }
    }

    pub(super) async fn cmd_save_ticket_edit(
        &mut self,
        ticket_id: String,
        draft: TicketEditDraft,
        close_after: bool,
    ) {
        let orig = self
            .ticket_details_cache
            .get(&ticket_id)
            .cloned()
            .or_else(|| self.service.load_cached_ticket_detail(&ticket_id).ok().flatten());
        let Some(orig) = orig else {
            (self.sink)(AppEvent::ErrorToast("Заявка не загружена".to_string()));
            return;
        };
        let req = match draft.build_patch_request(&orig.summary) {
            Ok(Some(r)) => r,
            Ok(None) => {
                (self.sink)(AppEvent::InfoToast("Изменений нет".to_string()));
                if close_after {
                    (self.sink)(AppEvent::TicketEditSaved {
                        ticket_id,
                        close_after: true,
                    });
                }
                return;
            }
            Err(msg) => {
                (self.sink)(AppEvent::ErrorToast(msg));
                return;
            }
        };
        match self.service.edit_ticket(&req).await {
            Ok(detail) => {
                self.ticket_details_cache
                    .insert(ticket_id.clone(), detail.clone());
                if let Some(slot) = self.tickets.iter_mut().find(|t| t.id == ticket_id) {
                    *slot = detail.summary.clone();
                }
                if let Some(slot) = self.home_tickets.iter_mut().find(|t| t.id == ticket_id) {
                    *slot = detail.summary.clone();
                }
                (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                    &detail,
                    &self.own_agent_id,
                    &self.ticket_system_data,
                    &self.entity_names,
                ))));
                self.emit_tickets(&TicketFilterQuery::default());
                if self.home_tickets_loaded {
                    self.emit_home_tickets();
                }
                (self.sink)(AppEvent::InfoToast("Заявка сохранена".to_string()));
                (self.sink)(AppEvent::TicketEditSaved {
                    ticket_id,
                    close_after,
                });
            }
            Err(err) => {
                (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
            }
        }
    }

    pub(super) async fn cmd_set_ticket_shadowing(
        &mut self,
        ticket_id: String,
        is_subscribed: bool,
        subscription_type: String,
    ) {
        let label = connect_core::subscription_label_ru(is_subscribed, Some(&subscription_type));
        let res = self
            .service
            .set_ticket_shadowing(&ticket_id, is_subscribed, &subscription_type);
        match res {
            Ok(()) => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.summary.is_subscribed = is_subscribed;
                    detail.summary.subscription_type = Some(subscription_type.clone());
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                if let Some(slot) = self.tickets.iter_mut().find(|t| t.id == ticket_id) {
                    slot.is_subscribed = is_subscribed;
                    slot.subscription_type = Some(subscription_type.clone());
                }
                if let Some(slot) = self.home_tickets.iter_mut().find(|t| t.id == ticket_id) {
                    slot.is_subscribed = is_subscribed;
                    slot.subscription_type = Some(subscription_type);
                }
                self.emit_tickets(&TicketFilterQuery::default());
                if self.home_tickets_loaded {
                    self.emit_home_tickets();
                }
                (self.sink)(AppEvent::InfoToast(format!("Отслеживание: {label}")));
            }
            Err(err) if self.demo_base_url.is_some() => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.summary.is_subscribed = is_subscribed;
                    detail.summary.subscription_type = Some(subscription_type.clone());
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                if let Some(slot) = self.tickets.iter_mut().find(|t| t.id == ticket_id) {
                    slot.is_subscribed = is_subscribed;
                    slot.subscription_type = Some(subscription_type.clone());
                }
                if let Some(slot) = self.home_tickets.iter_mut().find(|t| t.id == ticket_id) {
                    slot.is_subscribed = is_subscribed;
                    slot.subscription_type = Some(subscription_type);
                }
                self.emit_tickets(&TicketFilterQuery::default());
                if self.home_tickets_loaded {
                    self.emit_home_tickets();
                }
                (self.sink)(AppEvent::InfoToast(format!("Отслеживание (демо): {label}")));
                let _ = err;
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_send_ticket_message(&mut self, ticket_id: String, text: String) {
        if text.trim().is_empty() {
            return;
        }
        match self.service.send_ticket_message(&ticket_id, text.trim()).await {
            Ok(_) => {
                if let Ok(detail) = self.service.sync_ticket_detail(&ticket_id).await {
                    self.ticket_details_cache
                        .insert(ticket_id.clone(), detail.clone());
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        &detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_edit_ticket_message(
        &mut self,
        ticket_id: String,
        message_id: String,
        new_text: String,
    ) {
        if new_text.trim().is_empty() {
            (self.sink)(AppEvent::ErrorToast(
                "Текст комментария не может быть пустым".to_string(),
            ));
            return;
        }
        match self
            .service
            .edit_ticket_message(&ticket_id, &message_id, new_text.trim())
            .await
        {
            Ok(history) => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.history = history;
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                (self.sink)(AppEvent::InfoToast("Комментарий изменён".to_string()));
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_delete_ticket_message(&mut self, ticket_id: String, message_id: String) {
        match self
            .service
            .delete_ticket_message(&ticket_id, &message_id)
            .await
        {
            Ok(history) => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.history = history;
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                (self.sink)(AppEvent::InfoToast("Комментарий удалён".to_string()));
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_download_ticket_file(
        &mut self,
        ticket_id: String,
        file_id: String,
        file_name: String,
    ) {
        if let Some(existing_path) = self
            .ticket_details_cache
            .get(&ticket_id)
            .and_then(|d| d.files.iter().find(|f| f.id == file_id))
            .and_then(|f| f.local_path.as_deref())
            .filter(|p| std::path::Path::new(p).exists())
        {
            (self.sink)(AppEvent::FileReadyToOpen(PathBuf::from(existing_path)));
            return;
        }
        let dir = self.resolved_ticket_downloads_dir();
        let _ = tokio::fs::create_dir_all(&dir).await;
        let file = self
            .ticket_details_cache
            .get(&ticket_id)
            .and_then(|d| d.files.iter().find(|f| f.id == file_id))
            .cloned()
            .unwrap_or_else(|| connect_core::TicketFile {
                id: file_id,
                ticket_id,
                author_id: String::new(),
                hash: String::new(),
                name: file_name,
                size: 0,
                uploaded_at: String::new(),
                preview_url: None,
                url: String::new(),
                local_path: None,
            });
        match self.service.download_ticket_file(&file, &dir, None).await {
            Ok(dest) => (self.sink)(AppEvent::FileReadyToOpen(dest)),
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) fn spawn_auto_download_ticket_files(&mut self, files: &[connect_core::TicketFile]) {
        if !self.auto_download_settings.enabled_ticket || files.is_empty() {
            return;
        }
        let dir = self.resolved_ticket_downloads_dir();
        let max_bytes = if self.auto_download_settings.max_size_mb > 0 {
            u64::from(self.auto_download_settings.max_size_mb)
                .saturating_mul(1024 * 1024)
                .min(connect_core::MAX_UPLOAD_FILE_BYTES)
        } else {
            connect_core::MAX_UPLOAD_FILE_BYTES
        };

        for file in files {
            if file.name.trim().is_empty()
                || !crate::state::should_auto_download_ticket_file(
                    file.size,
                    &self.auto_download_settings,
                )
            {
                continue;
            }
            let target_path = connect_core::expected_ticket_file_path(&dir, file);
            if connect_core::is_dangerous_extension(std::path::Path::new(&file.name))
                || connect_core::is_dangerous_extension(&target_path)
            {
                continue;
            }
            let already_on_disk = file
                .local_path
                .as_deref()
                .filter(|p| !p.trim().is_empty() && std::path::Path::new(p).exists())
                .map(PathBuf::from)
                .or_else(|| target_path.exists().then_some(target_path.clone()));
            if let Some(existing_path) = already_on_disk {
                // Keep in-memory ticket detail cache synced with existing on-disk file path.
                if file
                    .local_path
                    .as_deref()
                    .map(|p| p.trim().is_empty())
                    .unwrap_or(true)
                {
                    if let Some(detail) = self.ticket_details_cache.get_mut(&file.ticket_id) {
                        if let Some(entry) = detail.files.iter_mut().find(|f| f.id == file.id) {
                            entry.local_path = Some(existing_path.to_string_lossy().to_string());
                        }
                    }
                }
                continue;
            }

            let dl_key = format!("ticket:{}:{}", file.ticket_id, file.id);
            if let Ok(map) = self.active_downloads.lock() {
                if map.contains_key(&dl_key) {
                    continue;
                }
            }

            let file_c = file.clone();
            let dir_c = dir.clone();
            let service = self.service.clone();
            let active_downloads = self.active_downloads.clone();
            let dl_key_task = dl_key.clone();

            let join = tokio::spawn(async move {
                let _ = tokio::fs::create_dir_all(&dir_c).await;
                let _ = service
                    .download_ticket_file_with_limit(&file_c, &dir_c, max_bytes, None)
                    .await;
                if let Ok(mut map) = active_downloads.lock() {
                    map.remove(&dl_key_task);
                }
            });

            if let Ok(mut map) = self.active_downloads.lock() {
                map.insert(dl_key, join.abort_handle());
            }
        }
    }

    pub(super) async fn cmd_open_create_ticket_form(
        &mut self,
        line_id: Option<String>,
        initiator_id: Option<String>,
        initiator_name: Option<String>,
        description: Option<String>,
    ) {
        self.load_and_emit_ticket_system_data();
        if self.ticket_system_data.statuses.is_empty()
            || self.ticket_system_data.channels.is_empty()
            || self.ticket_system_data.kinds.is_empty()
        {
            if let Ok(sys) = self.service.sync_ticket_system_data(None).await {
                self.ticket_system_data = sys;
                (self.sink)(AppEvent::TicketSystemDataUpdated(
                    build_ticket_system_options_vm(&self.ticket_system_data),
                ));
            }
        }

        let mut lines: Vec<TicketOptionVm> = Vec::new();
        let mut seen_lines = std::collections::HashSet::new();
        let kind_linked_lines: std::collections::HashSet<&str> = self
            .ticket_system_data
            .kinds
            .iter()
            .filter(|k| !k.is_deleted)
            .flat_map(|k| k.lines.iter().map(String::as_str))
            .collect();
        let filter_by_kind_links = !kind_linked_lines.is_empty();

        for sl in &self.support_lines {
            // Original `TicketsFragment` / `TicketDataInteractor.getTicketSupportLines`:
            // only provided support lines that have at least one active TicketKind linked.
            if !sl.is_provided {
                continue;
            }
            if filter_by_kind_links && !kind_linked_lines.contains(sl.id.as_str()) {
                continue;
            }
            if !sl.id.trim().is_empty() && seen_lines.insert(sl.id.clone()) {
                lines.push(TicketOptionVm {
                    id: sl.id.clone(),
                    label: sl.name.clone(),
                });
            }
        }
        for ch in &self.all_chats {
            if ch.kind == ChatKind::SupportLineProvided {
                if let Some(lid) = ch.line_id.as_deref().filter(|s| !s.trim().is_empty()) {
                    if filter_by_kind_links && !kind_linked_lines.contains(lid) {
                        continue;
                    }
                    if seen_lines.insert(lid.to_string()) {
                        let name = self
                            .entity_names
                            .lines
                            .get(lid)
                            .cloned()
                            .unwrap_or_else(|| lid.to_string());
                        lines.push(TicketOptionVm {
                            id: lid.to_string(),
                            label: name,
                        });
                    }
                }
            }
        }
        if let Some(ref pre_lid) = line_id {
            let trimmed = pre_lid.trim();
            if !trimmed.is_empty() && seen_lines.insert(trimmed.to_string()) {
                let name = self
                    .entity_names
                    .lines
                    .get(trimmed)
                    .cloned()
                    .unwrap_or_else(|| trimmed.to_string());
                lines.push(TicketOptionVm {
                    id: trimmed.to_string(),
                    label: name,
                });
            }
        }
        lines.sort_by(|a, b| a.label.cmp(&b.label));

        let selected_line_id = line_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_default();
        let selected_line_name = if selected_line_id.is_empty() {
            String::new()
        } else {
            lines
                .iter()
                .find(|l| l.id == selected_line_id)
                .map(|l| l.label.clone())
                .or_else(|| self.entity_names.lines.get(&selected_line_id).cloned())
                .unwrap_or_else(|| selected_line_id.clone())
        };

        let def_ch = default_connect_channel(&self.ticket_system_data);
        let def_st = default_new_status(&self.ticket_system_data);

        let defaults = TicketCreateDefaultsVm {
            lines,
            line_id: selected_line_id.clone(),
            line_name: selected_line_name,
            initiator_id: initiator_id.unwrap_or_default(),
            initiator_name: initiator_name.unwrap_or_default(),
            executor_id: self.own_agent_id.clone(),
            executor_name: self.own_user_name.clone(),
            channel_id: def_ch.map(|c| c.id.clone()).unwrap_or_default(),
            channel_name: def_ch
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "1С-Коннект".to_string()),
            status_id: def_st.map(|s| s.id.clone()).unwrap_or_default(),
            status_name: def_st
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Новая".to_string()),
            priority_code: "STANDARD".to_string(),
            priority_label: "Стандартный".to_string(),
            summary: String::new(),
            description: description.unwrap_or_default(),
        };

        (self.sink)(AppEvent::TicketCreateFormOpened(Box::new(defaults)));

        if !selected_line_id.is_empty() {
            self.cmd_select_create_ticket_line(selected_line_id).await;
        } else {
            (self.sink)(AppEvent::TicketCreateKindsUpdated(Vec::new()));
            (self.sink)(AppEvent::TicketCreateTypesUpdated(Vec::new()));
            (self.sink)(AppEvent::TicketCreateClientsUpdated(Vec::new()));
            (self.sink)(AppEvent::TicketExecutorsUpdated(Vec::new()));
        }
    }

    pub(super) async fn cmd_open_create_ticket_from_message(&mut self, message_id: Option<String>) {
        let mut line_id: Option<String> = None;
        let mut initiator_id: Option<String> = None;
        let mut initiator_name: Option<String> = None;

        if let Some(active_key) = self.active_chat_key.clone() {
            if let Some(chat) = self.find_chat(&active_key) {
                match chat.kind {
                    ChatKind::SupportLineProvided => {
                        line_id = chat.line_id.clone();
                        let client_uid = chat
                            .user_id
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| chat.target_id.clone());
                        if !client_uid.trim().is_empty() {
                            initiator_id = Some(client_uid);
                            initiator_name = Some(chat.title.clone());
                        }
                    }
                    ChatKind::SupportLineReceived => {
                        // Protocol rule: do NOT prefill line_id or initiator_id when creating
                        // a ticket from a received support line chat.
                    }
                    _ => {}
                }
            }
        }

        let description = message_id.and_then(|mid| {
            self.active_messages
                .iter()
                .find(|m| m.id == mid)
                .map(|m| m.text.trim().to_string())
                .filter(|s| !s.is_empty())
        });

        self.cmd_open_create_ticket_form(line_id, initiator_id, initiator_name, description)
            .await;
    }

    pub(super) async fn cmd_select_create_ticket_line(&mut self, line_id: String) {
        let trimmed = line_id.trim().to_string();
        let kinds = ticket_kinds_for_line(&self.ticket_system_data, &trimmed);
        (self.sink)(AppEvent::TicketCreateKindsUpdated(kinds));
        (self.sink)(AppEvent::TicketCreateTypesUpdated(Vec::new()));
        // Clear stale lists from previous line/ticket before awaiting network fetches.
        (self.sink)(AppEvent::TicketCreateClientsUpdated(Vec::new()));
        (self.sink)(AppEvent::TicketExecutorsUpdated(Vec::new()));

        if trimmed.is_empty() {
            return;
        }

        self.cmd_fetch_ticket_executors(Some(trimmed.clone())).await;
        self.cmd_search_ticket_clients(trimmed, String::new()).await;
    }

    pub(super) fn cmd_select_create_ticket_kind(&mut self, kind_id: String) {
        let trimmed = kind_id.trim();
        let types = if trimmed.is_empty() {
            Vec::new()
        } else {
            ticket_types_for_kind(&self.ticket_system_data, trimmed)
        };
        (self.sink)(AppEvent::TicketCreateTypesUpdated(types));
    }

    pub(super) async fn cmd_search_ticket_clients(&mut self, line_id: String, query: String) {
        let trimmed_line = line_id.trim();
        if trimmed_line.is_empty() {
            (self.sink)(AppEvent::TicketCreateClientsUpdated(Vec::new()));
            return;
        }
        match self
            .service
            .search_ticket_initiators(trimmed_line, query.trim())
            .await
        {
            Ok(candidates) => {
                let mut opts: Vec<TicketOptionVm> = Vec::with_capacity(candidates.len());
                for c in candidates {
                    if c.agent_id.is_empty() {
                        continue;
                    }
                    self.entity_names
                        .agents
                        .insert(c.agent_id.clone(), c.display_name.clone());
                    let label = if c.counterpart_name.trim().is_empty()
                        || c.counterpart_name
                            .trim()
                            .eq_ignore_ascii_case(c.display_name.trim())
                    {
                        c.display_name
                    } else {
                        format!("{} — {}", c.display_name, c.counterpart_name.trim())
                    };
                    opts.push(TicketOptionVm {
                        id: c.agent_id,
                        label,
                    });
                }
                (self.sink)(AppEvent::TicketCreateClientsUpdated(opts));
            }
            Err(err) => {
                warn!(error = %err, "Failed to search ticket initiators");
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::TicketCreateClientsUpdated(Vec::new()));
                }
            }
        }
    }

    pub(super) async fn cmd_create_ticket(&mut self, draft: TicketCreateDraft) {
        let req = match draft.validate_and_build(&self.ticket_system_data) {
            Ok(r) => r,
            Err(msg) => {
                (self.sink)(AppEvent::TicketCreateFailed(msg));
                return;
            }
        };

        match self.service.create_ticket(&req).await {
            Ok(detail) => {
                let tid = detail.summary.id.clone();
                let number = detail.summary.number.clone();
                self.ticket_details_cache
                    .insert(tid.clone(), detail.clone());
                if let Some(slot) = self.tickets.iter_mut().find(|t| t.id == tid) {
                    *slot = detail.summary.clone();
                } else {
                    self.tickets.insert(0, detail.summary.clone());
                }
                if ticket_involves_agent(&detail.summary, &self.own_agent_id) {
                    if let Some(slot) = self.home_tickets.iter_mut().find(|t| t.id == tid) {
                        *slot = detail.summary.clone();
                    } else {
                        self.home_tickets.insert(0, detail.summary.clone());
                    }
                }
                self.emit_tickets(&TicketFilterQuery::default());
                if self.home_tickets_loaded {
                    self.emit_home_tickets();
                }
                (self.sink)(AppEvent::TicketCreated {
                    ticket_id: tid,
                    number: number.clone(),
                });
                let num_lbl = if number.trim().is_empty() {
                    "Заявка создана".to_string()
                } else {
                    format!("Заявка № {} создана", number.trim().trim_start_matches('№').trim())
                };
                (self.sink)(AppEvent::InfoToast(num_lbl));
            }
            Err(err) => {
                warn!(error = %err, "create_ticket failed");
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::TicketCreateFailed(err.user_message_ru()));
                }
            }
        }
    }

    pub(super) async fn cmd_upload_ticket_file(&mut self, ticket_id: String, path: PathBuf) {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("файл")
            .to_string();
        (self.sink)(AppEvent::TicketFileUploadProgress {
            ticket_id: ticket_id.clone(),
            percent: 0,
            label: format!("Загрузка: {file_name}"),
        });

        let sink_p = self.sink.clone();
        let tid_p = ticket_id.clone();
        let name_p = file_name.clone();
        let progress: ProgressCallback = Arc::new(move |sent, total| {
            let pct = match total {
                Some(t) if t > 0 => ((sent.saturating_mul(100)) / t).min(100) as i32,
                _ => 50,
            };
            (sink_p)(AppEvent::TicketFileUploadProgress {
                ticket_id: tid_p.clone(),
                percent: pct,
                label: format!("Загрузка: {name_p} ({pct}%)"),
            });
        });

        let res = self
            .service
            .upload_ticket_file(&ticket_id, &path, Some(progress))
            .await;

        (self.sink)(AppEvent::TicketFileUploadProgress {
            ticket_id: ticket_id.clone(),
            percent: -1,
            label: String::new(),
        });

        match res {
            Ok(file) => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    if let Some(slot) = detail.files.iter_mut().find(|f| f.id == file.id) {
                        *slot = file.clone();
                    } else {
                        detail.files.push(file.clone());
                    }
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                } else if let Ok(Some(detail)) = self.service.load_cached_ticket_detail(&ticket_id)
                {
                    self.ticket_details_cache
                        .insert(ticket_id.clone(), detail.clone());
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        &detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                (self.sink)(AppEvent::InfoToast(format!(
                    "Файл «{}» прикреплён",
                    file.name
                )));
            }
            Err(err) => {
                warn!(error = %err, "upload_ticket_file failed");
                if err.is_auth_failure() {
                    self.handle_auth_failure(err).await;
                } else {
                    (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
                }
            }
        }
    }

    pub(super) async fn cmd_delete_ticket_file(&mut self, ticket_id: String, file_id: String) {
        let file = self
            .ticket_details_cache
            .get(&ticket_id)
            .and_then(|d| d.files.iter().find(|f| f.id == file_id))
            .cloned()
            .or_else(|| {
                self.service
                    .load_cached_ticket_detail(&ticket_id)
                    .ok()
                    .flatten()
                    .and_then(|d| d.files.into_iter().find(|f| f.id == file_id))
            });
        let Some(file) = file else {
            (self.sink)(AppEvent::ErrorToast("Файл не найден".to_string()));
            return;
        };

        let res = self.service.delete_ticket_file(&ticket_id, &file).await;
        match res {
            Ok(files) => {
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.files = files;
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                (self.sink)(AppEvent::TicketFileDeleted {
                    ticket_id,
                    file_id,
                });
                (self.sink)(AppEvent::InfoToast("Файл удалён из заявки".to_string()));
            }
            Err(err) if self.demo_base_url.is_some() => {
                if let Some(ref base) = self.demo_base_url {
                    if let Ok(u) = url::Url::parse(base) {
                        if let (Some(host), Some(port)) = (u.host_str(), u.port()) {
                            if let Ok(mut sock) =
                                tokio::net::TcpStream::connect((host, port)).await
                            {
                                use tokio::io::AsyncWriteExt;
                                let req = format!(
                                    "DELETE /v1/demo/ticket/file/?ticket_id={ticket_id}&file_id={file_id} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                                    crate::demo::DEMO_AUTH_TOKEN
                                );
                                let _ = sock.write_all(req.as_bytes()).await;
                                let _ = sock.shutdown().await;
                            }
                        }
                    }
                }
                if let Ok(store) = connect_core::LocalStore::open(&self.config.db_path) {
                    let _ = store.delete_ticket_file(&ticket_id, &file_id);
                }
                if let Some(detail) = self.ticket_details_cache.get_mut(&ticket_id) {
                    detail.files.retain(|f| f.id != file_id);
                    (self.sink)(AppEvent::TicketDetailUpdated(Box::new(build_ticket_detail_vm(
                        detail,
                        &self.own_agent_id,
                        &self.ticket_system_data,
                        &self.entity_names,
                    ))));
                }
                (self.sink)(AppEvent::TicketFileDeleted {
                    ticket_id,
                    file_id,
                });
                (self.sink)(AppEvent::InfoToast("Файл удалён (демо)".to_string()));
                let _ = err;
            }
            Err(err) => {
                warn!(error = %err, "delete_ticket_file failed");
                (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
            }
        }
    }

    pub(super) async fn cmd_open_ticket_client_chat(&mut self, ticket_id: String) {
        let tid = ticket_id.trim();
        let summary = self
            .ticket_details_cache
            .get(tid)
            .map(|d| d.summary.clone())
            .or_else(|| self.tickets.iter().find(|t| t.id == tid).cloned())
            .or_else(|| self.home_tickets.iter().find(|t| t.id == tid).cloned());

        let Some(t) = summary else {
            (self.sink)(AppEvent::InfoToast(
                "Связанный чат клиента не найден".to_string(),
            ));
            return;
        };

        let line_id = t.support_line_id.trim();
        let initiator_id = t.initiator_id.trim();
        let initiator_name = t.initiator_name.trim().to_lowercase();

        let matches_user = |c: &connect_core::ChatSummary| -> bool {
            if !initiator_id.is_empty()
                && (c.user_id.as_deref() == Some(initiator_id) || c.target_id == initiator_id)
            {
                return true;
            }
            if !initiator_name.is_empty() {
                let title_l = c.title.trim().to_lowercase();
                if title_l == initiator_name
                    || (initiator_name.chars().count() >= 4 && title_l.contains(&initiator_name))
                {
                    return true;
                }
            }
            false
        };

        let target = self
            .all_chats
            .iter()
            .find(|c| {
                c.kind == connect_core::ChatKind::SupportLineProvided
                    && !line_id.is_empty()
                    && c.line_id.as_deref() == Some(line_id)
                    && matches_user(c)
            })
            .or_else(|| {
                self.all_chats.iter().find(|c| {
                    c.kind == connect_core::ChatKind::SupportLineProvided && matches_user(c)
                })
            })
            .or_else(|| {
                self.all_chats
                    .iter()
                    .find(|c| c.kind == connect_core::ChatKind::P2P && matches_user(c))
            })
            .cloned();

        let Some(chat) = target else {
            (self.sink)(AppEvent::InfoToast(
                "Связанный чат клиента не найден".to_string(),
            ));
            return;
        };

        let target_section = match chat.kind {
            connect_core::ChatKind::SupportLineReceived => 1,
            connect_core::ChatKind::SupportLineProvided => 2,
            _ => 4,
        };
        self.active_section = target_section;
        if target_section == 2 {
            if let Some(lid) = chat.line_id.as_deref().filter(|s| !s.is_empty()) {
                self.selected_client_line_id = Some(lid.to_string());
                self.emit_client_lines();
            }
        }
        self.emit_filtered_chats();
        self.cmd_select_chat(chat.chat_key.clone()).await;
        (self.sink)(AppEvent::NavigateToChat {
            section: target_section,
            chat_key: chat.chat_key,
            message_id: None,
        });
    }
}
