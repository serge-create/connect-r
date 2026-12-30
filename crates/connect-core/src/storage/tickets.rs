use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};

use crate::error::ConnectError;
use crate::tickets::{
    TicketAdditionalFieldDef, TicketAdditionalFieldValue, TicketChannel, TicketFile,
    TicketHistoryItem, TicketKind, TicketStatus, TicketSummary, TicketSystemData, TicketType,
};

use super::LocalStore;

impl LocalStore {
    // ========================================================================
    // Tickets (Service Desk) cache
    // ========================================================================

    pub fn save_ticket_system_data(&mut self, data: &TicketSystemData) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO ticket_statuses (
                        id, owner_id, name, status_type, next_statuses_json,
                        next_statuses_receiver_json, is_deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET
                        owner_id = excluded.owner_id,
                        name = excluded.name,
                        status_type = excluded.status_type,
                        next_statuses_json = excluded.next_statuses_json,
                        next_statuses_receiver_json = excluded.next_statuses_receiver_json,
                        is_deleted = excluded.is_deleted",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for s in &data.statuses {
                let next_json = serde_json::to_string(&s.next_statuses).unwrap_or_else(|_| "[]".to_string());
                let next_rec_json =
                    serde_json::to_string(&s.next_statuses_for_receiver).unwrap_or_else(|_| "[]".to_string());
                stmt.execute(params![
                    s.id,
                    s.owner_id,
                    s.name,
                    s.status_type,
                    next_json,
                    next_rec_json,
                    if s.is_deleted { 1i32 } else { 0i32 },
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO ticket_channels (
                        id, owner_id, name, channel_type, is_default, is_deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(id) DO UPDATE SET
                        owner_id = excluded.owner_id,
                        name = excluded.name,
                        channel_type = excluded.channel_type,
                        is_default = excluded.is_default,
                        is_deleted = excluded.is_deleted",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for c in &data.channels {
                stmt.execute(params![
                    c.id,
                    c.owner_id,
                    c.name,
                    c.channel_type,
                    if c.is_default { 1i32 } else { 0i32 },
                    if c.is_deleted { 1i32 } else { 0i32 },
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO ticket_kinds (
                        id, owner_id, name, description, type_ids_json, line_ids_json, is_deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET
                        owner_id = excluded.owner_id,
                        name = excluded.name,
                        description = excluded.description,
                        type_ids_json = excluded.type_ids_json,
                        line_ids_json = excluded.line_ids_json,
                        is_deleted = excluded.is_deleted",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for k in &data.kinds {
                let types_json = serde_json::to_string(&k.types).unwrap_or_else(|_| "[]".to_string());
                let lines_json = serde_json::to_string(&k.lines).unwrap_or_else(|_| "[]".to_string());
                stmt.execute(params![
                    k.id,
                    k.owner_id,
                    k.name,
                    k.description,
                    types_json,
                    lines_json,
                    if k.is_deleted { 1i32 } else { 0i32 },
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO ticket_types (
                        id, owner_id, name, additional_fields_json, is_deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                        owner_id = excluded.owner_id,
                        name = excluded.name,
                        additional_fields_json = excluded.additional_fields_json,
                        is_deleted = excluded.is_deleted",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for t in &data.types {
                let fields_json =
                    serde_json::to_string(&t.additional_fields).unwrap_or_else(|_| "[]".to_string());
                stmt.execute(params![
                    t.id,
                    t.owner_id,
                    t.name,
                    fields_json,
                    if t.is_deleted { 1i32 } else { 0i32 },
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_ticket_channel(&self, c: &TicketChannel) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "INSERT INTO ticket_channels (
                    id, owner_id, name, channel_type, is_default, is_deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                    owner_id = CASE WHEN excluded.owner_id <> '' THEN excluded.owner_id ELSE ticket_channels.owner_id END,
                    name = excluded.name,
                    channel_type = excluded.channel_type,
                    is_default = excluded.is_default,
                    is_deleted = excluded.is_deleted",
                params![
                    c.id,
                    c.owner_id,
                    c.name,
                    c.channel_type,
                    if c.is_default { 1i32 } else { 0i32 },
                    if c.is_deleted { 1i32 } else { 0i32 },
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_ticket_status(&self, s: &TicketStatus) -> Result<(), ConnectError> {
        let next_json =
            serde_json::to_string(&s.next_statuses).unwrap_or_else(|_| "[]".to_string());
        let next_rec_json = serde_json::to_string(&s.next_statuses_for_receiver)
            .unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "INSERT INTO ticket_statuses (
                    id, owner_id, name, status_type, next_statuses_json,
                    next_statuses_receiver_json, is_deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    owner_id = CASE WHEN excluded.owner_id <> '' THEN excluded.owner_id ELSE ticket_statuses.owner_id END,
                    name = excluded.name,
                    status_type = excluded.status_type,
                    next_statuses_json = excluded.next_statuses_json,
                    next_statuses_receiver_json = excluded.next_statuses_receiver_json,
                    is_deleted = excluded.is_deleted",
                params![
                    s.id,
                    s.owner_id,
                    s.name,
                    s.status_type,
                    next_json,
                    next_rec_json,
                    if s.is_deleted { 1i32 } else { 0i32 },
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn mark_ticket_status_deleted(&self, id: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE ticket_statuses SET is_deleted = 1 WHERE id = ?1",
                params![id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_ticket_kind(&self, k: &TicketKind) -> Result<(), ConnectError> {
        let types_json = serde_json::to_string(&k.types).unwrap_or_else(|_| "[]".to_string());
        let lines_json = serde_json::to_string(&k.lines).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "INSERT INTO ticket_kinds (
                    id, owner_id, name, description, type_ids_json, line_ids_json, is_deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    owner_id = CASE WHEN excluded.owner_id <> '' THEN excluded.owner_id ELSE ticket_kinds.owner_id END,
                    name = excluded.name,
                    description = COALESCE(excluded.description, ticket_kinds.description),
                    type_ids_json = excluded.type_ids_json,
                    line_ids_json = excluded.line_ids_json,
                    is_deleted = excluded.is_deleted",
                params![
                    k.id,
                    k.owner_id,
                    k.name,
                    k.description,
                    types_json,
                    lines_json,
                    if k.is_deleted { 1i32 } else { 0i32 },
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn mark_ticket_kind_deleted(&self, id: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE ticket_kinds SET is_deleted = 1 WHERE id = ?1",
                params![id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_ticket_kind_link(
        &self,
        kind_id: &str,
        column: &str,
        target_id: &str,
        add: bool,
    ) -> Result<bool, ConnectError> {
        if column != "line_ids_json" && column != "type_ids_json" {
            return Ok(false);
        }
        let select_sql = format!("SELECT {column} FROM ticket_kinds WHERE id = ?1");
        let current_raw: Option<String> = self
            .conn
            .query_row(&select_sql, params![kind_id], |row| row.get(0))
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let Some(raw) = current_raw else {
            return Ok(false);
        };
        let mut ids: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        if add {
            if !ids.iter().any(|x| x == target_id) {
                ids.push(target_id.to_string());
            }
        } else {
            ids.retain(|x| x != target_id);
        }
        let updated_json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_string());
        let update_sql = format!("UPDATE ticket_kinds SET {column} = ?2 WHERE id = ?1");
        self.conn
            .execute(&update_sql, params![kind_id, updated_json])
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(true)
    }

    pub fn upsert_ticket_type(&self, t: &TicketType) -> Result<(), ConnectError> {
        let fields_json =
            serde_json::to_string(&t.additional_fields).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "INSERT INTO ticket_types (
                    id, owner_id, name, additional_fields_json, is_deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                    owner_id = CASE WHEN excluded.owner_id <> '' THEN excluded.owner_id ELSE ticket_types.owner_id END,
                    name = excluded.name,
                    additional_fields_json = excluded.additional_fields_json,
                    is_deleted = excluded.is_deleted",
                params![
                    t.id,
                    t.owner_id,
                    t.name,
                    fields_json,
                    if t.is_deleted { 1i32 } else { 0i32 },
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn mark_ticket_type_deleted(&self, id: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE ticket_types SET is_deleted = 1 WHERE id = ?1",
                params![id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_ticket_system_data(
        &self,
        owner_id: Option<&str>,
    ) -> Result<TicketSystemData, ConnectError> {
        let mut statuses = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, owner_id, name, status_type, next_statuses_json,
                            next_statuses_receiver_json, is_deleted
                     FROM ticket_statuses
                     ORDER BY name ASC",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| {
                    let next_raw: String = row.get(4)?;
                    let next_rec_raw: String = row.get(5)?;
                    Ok(TicketStatus {
                        id: row.get(0)?,
                        owner_id: row.get(1)?,
                        name: row.get(2)?,
                        status_type: row.get(3)?,
                        next_statuses: serde_json::from_str(&next_raw).unwrap_or_default(),
                        next_statuses_for_receiver: serde_json::from_str(&next_rec_raw)
                            .unwrap_or_default(),
                        is_deleted: row.get::<_, i32>(6)? != 0,
                    })
                })
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for r in rows {
                statuses.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
            }
        }

        let mut channels = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, owner_id, name, channel_type, is_default, is_deleted
                     FROM ticket_channels
                     ORDER BY name ASC",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(TicketChannel {
                        id: row.get(0)?,
                        owner_id: row.get(1)?,
                        name: row.get(2)?,
                        channel_type: row.get(3)?,
                        is_default: row.get::<_, i32>(4)? != 0,
                        is_deleted: row.get::<_, i32>(5)? != 0,
                    })
                })
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for r in rows {
                channels.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
            }
        }

        let mut kinds = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, owner_id, name, description, type_ids_json, line_ids_json, is_deleted
                     FROM ticket_kinds
                     ORDER BY name ASC",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| {
                    let types_raw: String = row.get(4)?;
                    let lines_raw: String = row.get(5)?;
                    Ok(TicketKind {
                        id: row.get(0)?,
                        owner_id: row.get(1)?,
                        name: row.get(2)?,
                        description: row.get(3)?,
                        types: serde_json::from_str(&types_raw).unwrap_or_default(),
                        lines: serde_json::from_str(&lines_raw).unwrap_or_default(),
                        is_deleted: row.get::<_, i32>(6)? != 0,
                    })
                })
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for r in rows {
                kinds.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
            }
        }

        let mut types = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, owner_id, name, additional_fields_json, is_deleted
                     FROM ticket_types
                     ORDER BY name ASC",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| {
                    let fields_raw: String = row.get(3)?;
                    let additional_fields: Vec<TicketAdditionalFieldDef> =
                        serde_json::from_str(&fields_raw).unwrap_or_default();
                    Ok(TicketType {
                        id: row.get(0)?,
                        owner_id: row.get(1)?,
                        name: row.get(2)?,
                        additional_fields,
                        is_deleted: row.get::<_, i32>(4)? != 0,
                    })
                })
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for r in rows {
                types.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
            }
        }

        if let Some(oid) = owner_id.map(str::trim).filter(|s| !s.is_empty()) {
            if statuses.iter().any(|s| s.owner_id == oid) {
                statuses.retain(|s| s.owner_id == oid);
            }
            if channels.iter().any(|c| c.owner_id == oid) {
                channels.retain(|c| c.owner_id == oid);
            }
            if kinds.iter().any(|k| k.owner_id == oid) {
                kinds.retain(|k| k.owner_id == oid);
            }
            if types.iter().any(|t| t.owner_id == oid) {
                types.retain(|t| t.owner_id == oid);
            }
        }

        Ok(TicketSystemData {
            channels,
            statuses,
            kinds,
            types,
        })
    }

    pub fn upsert_tickets(&mut self, tickets: &[TicketSummary]) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO tickets (
                        id, owner_id, transaction_id, support_line_id, number,
                        creation_time, update_time, channel_id, channel_name,
                        status_id, status_name, status_type, kind_id, kind_name,
                        type_id, type_name, initiator_id, initiator_name,
                        counterpart_id, counterpart_name, executor_id, executor_name,
                        author_id, author_name, summary, description, priority,
                        duration, deadline, result, additional_fields_json,
                        is_subscribed, has_important_events, unread_count,
                        last_read_time, subscription_type
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                        ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26,
                        ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36
                     )
                     ON CONFLICT(id) DO UPDATE SET
                        owner_id = CASE WHEN excluded.owner_id <> '' THEN excluded.owner_id ELSE tickets.owner_id END,
                        transaction_id = CASE WHEN excluded.transaction_id <> '' THEN excluded.transaction_id ELSE tickets.transaction_id END,
                        support_line_id = CASE WHEN excluded.support_line_id <> '' THEN excluded.support_line_id ELSE tickets.support_line_id END,
                        number = CASE WHEN excluded.number <> '' THEN excluded.number ELSE tickets.number END,
                        creation_time = CASE WHEN excluded.creation_time <> '' THEN excluded.creation_time ELSE tickets.creation_time END,
                        update_time = COALESCE(excluded.update_time, tickets.update_time),
                        channel_id = CASE WHEN excluded.channel_id <> '' THEN excluded.channel_id ELSE tickets.channel_id END,
                        channel_name = CASE WHEN excluded.channel_name <> '' THEN excluded.channel_name ELSE tickets.channel_name END,
                        status_id = CASE WHEN excluded.status_id <> '' THEN excluded.status_id ELSE tickets.status_id END,
                        status_name = CASE WHEN excluded.status_name <> '' THEN excluded.status_name ELSE tickets.status_name END,
                        status_type = CASE WHEN excluded.status_type <> '' THEN excluded.status_type ELSE tickets.status_type END,
                        kind_id = CASE WHEN excluded.kind_id <> '' THEN excluded.kind_id ELSE tickets.kind_id END,
                        kind_name = CASE WHEN excluded.kind_name <> '' THEN excluded.kind_name ELSE tickets.kind_name END,
                        type_id = CASE WHEN excluded.type_id <> '' THEN excluded.type_id ELSE tickets.type_id END,
                        type_name = CASE WHEN excluded.type_name <> '' THEN excluded.type_name ELSE tickets.type_name END,
                        initiator_id = CASE WHEN excluded.initiator_id <> '' THEN excluded.initiator_id ELSE tickets.initiator_id END,
                        initiator_name = CASE WHEN excluded.initiator_name <> '' THEN excluded.initiator_name ELSE tickets.initiator_name END,
                        counterpart_id = CASE WHEN excluded.counterpart_id <> '' THEN excluded.counterpart_id ELSE tickets.counterpart_id END,
                        counterpart_name = CASE WHEN excluded.counterpart_name <> '' THEN excluded.counterpart_name ELSE tickets.counterpart_name END,
                        executor_id = excluded.executor_id,
                        executor_name = CASE WHEN excluded.executor_name <> '' THEN excluded.executor_name ELSE tickets.executor_name END,
                        author_id = COALESCE(excluded.author_id, tickets.author_id),
                        author_name = COALESCE(excluded.author_name, tickets.author_name),
                        summary = excluded.summary,
                        description = excluded.description,
                        priority = CASE WHEN excluded.priority <> '' THEN excluded.priority ELSE tickets.priority END,
                        duration = excluded.duration,
                        deadline = excluded.deadline,
                        result = COALESCE(excluded.result, tickets.result),
                        additional_fields_json = CASE WHEN excluded.additional_fields_json <> '[]' THEN excluded.additional_fields_json ELSE tickets.additional_fields_json END,
                        is_subscribed = excluded.is_subscribed,
                        has_important_events = excluded.has_important_events,
                        unread_count = excluded.unread_count,
                        last_read_time = COALESCE(excluded.last_read_time, tickets.last_read_time),
                        subscription_type = COALESCE(excluded.subscription_type, tickets.subscription_type)",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for t in tickets {
                let fields_json =
                    serde_json::to_string(&t.additional_fields).unwrap_or_else(|_| "[]".to_string());
                stmt.execute(params![
                    t.id,
                    t.owner_id,
                    t.transaction_id,
                    t.support_line_id,
                    t.number,
                    t.creation_time,
                    t.update_time,
                    t.channel_id,
                    t.channel_name,
                    t.status_id,
                    t.status_name,
                    t.status_type,
                    t.kind_id,
                    t.kind_name,
                    t.type_id,
                    t.type_name,
                    t.initiator_id,
                    t.initiator_name,
                    t.counterpart_id,
                    t.counterpart_name,
                    t.executor_id,
                    t.executor_name,
                    t.author_id,
                    t.author_name,
                    t.summary,
                    t.description,
                    t.priority,
                    t.duration,
                    t.deadline,
                    t.result,
                    fields_json,
                    if t.is_subscribed { 1i32 } else { 0i32 },
                    if t.has_important_events { 1i32 } else { 0i32 },
                    t.unread_count,
                    t.last_read_time,
                    t.subscription_type,
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }
        tx.commit().map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_ticket(&mut self, ticket: &TicketSummary) -> Result<(), ConnectError> {
        self.upsert_tickets(std::slice::from_ref(ticket))
    }

    pub fn load_tickets(&self) -> Result<Vec<TicketSummary>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, owner_id, transaction_id, support_line_id, number,
                        creation_time, update_time, channel_id, channel_name,
                        status_id, status_name, status_type, kind_id, kind_name,
                        type_id, type_name, initiator_id, initiator_name,
                        counterpart_id, counterpart_name, executor_id, executor_name,
                        author_id, author_name, summary, description, priority,
                        duration, deadline, result, additional_fields_json,
                        is_subscribed, has_important_events, unread_count,
                        last_read_time, subscription_type
                 FROM tickets
                 ORDER BY creation_time DESC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], map_ticket_row)
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn load_ticket(&self, ticket_id: &str) -> Result<Option<TicketSummary>, ConnectError> {
        self.conn
            .query_row(
                "SELECT id, owner_id, transaction_id, support_line_id, number,
                        creation_time, update_time, channel_id, channel_name,
                        status_id, status_name, status_type, kind_id, kind_name,
                        type_id, type_name, initiator_id, initiator_name,
                        counterpart_id, counterpart_name, executor_id, executor_name,
                        author_id, author_name, summary, description, priority,
                        duration, deadline, result, additional_fields_json,
                        is_subscribed, has_important_events, unread_count,
                        last_read_time, subscription_type
                 FROM tickets WHERE id = ?1",
                params![ticket_id],
                map_ticket_row,
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn replace_ticket_history(
        &mut self,
        ticket_id: &str,
        items: &[TicketHistoryItem],
    ) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM ticket_history WHERE ticket_id = ?1",
            params![ticket_id],
        )
        .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO ticket_history (
                        ticket_id, entry_key, author_id, author_name, item_type,
                        changed_field, change_time, old_value, new_value,
                        transaction_id, message_id, is_outgoing, is_edited, is_deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                     ON CONFLICT(ticket_id, entry_key) DO UPDATE SET
                        author_id = excluded.author_id,
                        author_name = excluded.author_name,
                        item_type = excluded.item_type,
                        changed_field = excluded.changed_field,
                        change_time = excluded.change_time,
                        old_value = excluded.old_value,
                        new_value = excluded.new_value,
                        transaction_id = excluded.transaction_id,
                        message_id = excluded.message_id,
                        is_outgoing = excluded.is_outgoing,
                        is_edited = excluded.is_edited,
                        is_deleted = excluded.is_deleted",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for it in items {
                stmt.execute(params![
                    it.ticket_id,
                    it.entry_key,
                    it.author_id,
                    it.author_name,
                    it.item_type,
                    it.changed_field,
                    it.change_time,
                    it.old_value,
                    it.new_value,
                    it.transaction_id,
                    it.message_id,
                    if it.is_outgoing { 1i32 } else { 0i32 },
                    if it.is_edited { 1i32 } else { 0i32 },
                    if it.is_deleted { 1i32 } else { 0i32 },
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }
        tx.commit().map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_ticket_history(&self, ticket_id: &str) -> Result<Vec<TicketHistoryItem>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT ticket_id, entry_key, author_id, author_name, item_type,
                        changed_field, change_time, old_value, new_value,
                        transaction_id, message_id, is_outgoing, is_edited, is_deleted
                 FROM ticket_history
                 WHERE ticket_id = ?1
                 ORDER BY change_time ASC, entry_key ASC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![ticket_id], |row| {
                Ok(TicketHistoryItem {
                    ticket_id: row.get(0)?,
                    entry_key: row.get(1)?,
                    author_id: row.get(2)?,
                    author_name: row.get(3)?,
                    item_type: row.get(4)?,
                    changed_field: row.get(5)?,
                    change_time: row.get(6)?,
                    old_value: row.get(7)?,
                    new_value: row.get(8)?,
                    transaction_id: row.get(9)?,
                    message_id: row.get(10)?,
                    is_outgoing: row.get::<_, i32>(11)? != 0,
                    is_edited: row.get::<_, i32>(12)? != 0,
                    is_deleted: row.get::<_, i32>(13)? != 0,
                })
            })
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_ticket_message(&self, item: &TicketHistoryItem) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "INSERT INTO ticket_history (
                    ticket_id, entry_key, author_id, author_name, item_type,
                    changed_field, change_time, old_value, new_value,
                    transaction_id, message_id, is_outgoing, is_edited, is_deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(ticket_id, entry_key) DO UPDATE SET
                    author_name = CASE WHEN excluded.author_name <> '' THEN excluded.author_name ELSE ticket_history.author_name END,
                    new_value = excluded.new_value,
                    is_edited = excluded.is_edited,
                    is_deleted = excluded.is_deleted",
                params![
                    item.ticket_id,
                    item.entry_key,
                    item.author_id,
                    item.author_name,
                    item.item_type,
                    item.changed_field,
                    item.change_time,
                    item.old_value,
                    item.new_value,
                    item.transaction_id,
                    item.message_id,
                    if item.is_outgoing { 1i32 } else { 0i32 },
                    if item.is_edited { 1i32 } else { 0i32 },
                    if item.is_deleted { 1i32 } else { 0i32 },
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn edit_ticket_message(
        &self,
        ticket_id: &str,
        message_id: &str,
        new_text: &str,
    ) -> Result<bool, ConnectError> {
        let updated = self
            .conn
            .execute(
                "UPDATE ticket_history
                 SET new_value = ?3, is_edited = 1
                 WHERE ticket_id = ?1 AND (message_id = ?2 OR entry_key = ?2)",
                params![ticket_id, message_id, new_text],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(updated > 0)
    }

    pub fn remove_ticket_message(
        &self,
        ticket_id: &str,
        message_id: &str,
    ) -> Result<bool, ConnectError> {
        let updated = self
            .conn
            .execute(
                "UPDATE ticket_history
                 SET new_value = '', is_deleted = 1
                 WHERE ticket_id = ?1 AND (message_id = ?2 OR entry_key = ?2)",
                params![ticket_id, message_id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(updated > 0)
    }

    pub fn replace_ticket_files(
        &mut self,
        ticket_id: &str,
        files: &[TicketFile],
    ) -> Result<(), ConnectError> {
        let existing_paths: HashMap<String, String> = self
            .load_ticket_files(ticket_id)?
            .into_iter()
            .filter_map(|f| f.local_path.map(|p| (f.id, p)))
            .collect();

        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM ticket_files WHERE ticket_id = ?1",
            params![ticket_id],
        )
        .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO ticket_files (
                        id, ticket_id, author_id, hash, name, size,
                        uploaded_at, preview_url, url, local_path
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for f in files {
                let local = f
                    .local_path
                    .clone()
                    .or_else(|| existing_paths.get(&f.id).cloned());
                stmt.execute(params![
                    f.id,
                    f.ticket_id,
                    f.author_id,
                    f.hash,
                    f.name,
                    f.size,
                    f.uploaded_at,
                    f.preview_url,
                    f.url,
                    local,
                ])
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            }
        }
        tx.commit().map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_ticket_file(&self, f: &TicketFile) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "INSERT INTO ticket_files (
                    id, ticket_id, author_id, hash, name, size,
                    uploaded_at, preview_url, url, local_path
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(ticket_id, id) DO UPDATE SET
                    name = excluded.name,
                    size = excluded.size,
                    url = excluded.url,
                    preview_url = COALESCE(excluded.preview_url, ticket_files.preview_url),
                    local_path = COALESCE(excluded.local_path, ticket_files.local_path)",
                params![
                    f.id,
                    f.ticket_id,
                    f.author_id,
                    f.hash,
                    f.name,
                    f.size,
                    f.uploaded_at,
                    f.preview_url,
                    f.url,
                    f.local_path,
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn delete_ticket_file(&self, ticket_id: &str, file_id: &str) -> Result<bool, ConnectError> {
        let deleted = self
            .conn
            .execute(
                "DELETE FROM ticket_files WHERE ticket_id = ?1 AND id = ?2",
                params![ticket_id, file_id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(deleted > 0)
    }

    pub fn update_ticket_file_local_path(
        &self,
        ticket_id: &str,
        file_id: &str,
        local_path: &str,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE ticket_files SET local_path = ?3 WHERE ticket_id = ?1 AND id = ?2",
                params![ticket_id, file_id, local_path],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_ticket_files(&self, ticket_id: &str) -> Result<Vec<TicketFile>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, ticket_id, author_id, hash, name, size,
                        uploaded_at, preview_url, url, local_path
                 FROM ticket_files
                 WHERE ticket_id = ?1
                 ORDER BY uploaded_at ASC, name ASC",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![ticket_id], |row| {
                Ok(TicketFile {
                    id: row.get(0)?,
                    ticket_id: row.get(1)?,
                    author_id: row.get(2)?,
                    hash: row.get(3)?,
                    name: row.get(4)?,
                    size: row.get(5)?,
                    uploaded_at: row.get(6)?,
                    preview_url: row.get(7)?,
                    url: row.get(8)?,
                    local_path: row.get(9)?,
                })
            })
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn mark_ticket_read(&self, ticket_id: &str, at_time: &str) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE tickets
                 SET unread_count = 0, has_important_events = 0, last_read_time = ?2
                 WHERE id = ?1",
                params![ticket_id, at_time],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_ticket_unread(
        &self,
        ticket_id: &str,
        unread_count: i32,
        is_subscribed: bool,
        has_important_events: bool,
        subscription_type: Option<&str>,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE tickets
                 SET unread_count = ?2,
                     is_subscribed = ?3,
                     has_important_events = ?4,
                     subscription_type = COALESCE(?5, subscription_type)
                 WHERE id = ?1",
                params![
                    ticket_id,
                    unread_count,
                    if is_subscribed { 1i32 } else { 0i32 },
                    if has_important_events { 1i32 } else { 0i32 },
                    subscription_type,
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_ticket_shadowing(
        &self,
        ticket_id: &str,
        is_subscribed: bool,
        subscription_type: Option<&str>,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE tickets
                 SET is_subscribed = ?2,
                     subscription_type = COALESCE(?3, subscription_type)
                 WHERE id = ?1",
                params![
                    ticket_id,
                    if is_subscribed { 1i32 } else { 0i32 },
                    subscription_type,
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn update_ticket_transaction(
        &self,
        ticket_id: &str,
        transaction_id: &str,
    ) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE tickets SET transaction_id = ?2 WHERE id = ?1",
                params![ticket_id, transaction_id],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn total_unread_tickets(&self) -> Result<i32, ConnectError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM tickets WHERE unread_count > 0",
                [],
                |row| row.get::<_, i32>(0),
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }
}

fn map_ticket_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TicketSummary> {
    let fields_raw: String = row.get(30)?;
    let additional_fields: Vec<TicketAdditionalFieldValue> =
        serde_json::from_str(&fields_raw).unwrap_or_default();
    Ok(TicketSummary {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        transaction_id: row.get(2)?,
        support_line_id: row.get(3)?,
        number: row.get(4)?,
        creation_time: row.get(5)?,
        update_time: row.get(6)?,
        channel_id: row.get(7)?,
        channel_name: row.get(8)?,
        status_id: row.get(9)?,
        status_name: row.get(10)?,
        status_type: row.get(11)?,
        kind_id: row.get(12)?,
        kind_name: row.get(13)?,
        type_id: row.get(14)?,
        type_name: row.get(15)?,
        initiator_id: row.get(16)?,
        initiator_name: row.get(17)?,
        counterpart_id: row.get(18)?,
        counterpart_name: row.get(19)?,
        executor_id: row.get(20)?,
        executor_name: row.get(21)?,
        author_id: row.get(22)?,
        author_name: row.get(23)?,
        summary: row.get(24)?,
        description: row.get(25)?,
        priority: row.get(26)?,
        duration: row.get(27)?,
        deadline: row.get(28)?,
        result: row.get(29)?,
        additional_fields,
        is_subscribed: row.get::<_, i32>(31)? != 0,
        has_important_events: row.get::<_, i32>(32)? != 0,
        unread_count: row.get(33)?,
        last_read_time: row.get(34)?,
        subscription_type: row.get(35)?,
    })
}

