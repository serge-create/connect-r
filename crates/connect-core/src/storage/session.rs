use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};

use crate::diagnostics::HostCheckTarget;
use crate::error::ConnectError;
use crate::models::{ActiveSessionResponse, SessionState, SupportLineSummary};

use super::LocalStore;

impl LocalStore {
    pub fn save_session(&self, session: &SessionState) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "INSERT INTO session (
                    id, router_url, rest_url, login, password_md5, agent_id,
                    user_display_name, token, remember_me, fs_url,
                    session_id, xmpp_url, xmpp_password, xmpp_domain,
                    agent_type, partner_id, organization_id, access_to_service_desk,
                    is_imported, user_surname, user_name, user_patronymic,
                    user_email, user_post, user_department, user_phone,
                    user_birthday, organization_name, user_avatar_url
                 )
                 VALUES (
                    1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
                    ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28
                 )
                 ON CONFLICT(id) DO UPDATE SET
                   router_url = excluded.router_url,
                   rest_url = excluded.rest_url,
                   login = excluded.login,
                   password_md5 = excluded.password_md5,
                   agent_id = excluded.agent_id,
                   user_display_name = excluded.user_display_name,
                   token = excluded.token,
                   remember_me = excluded.remember_me,
                   fs_url = excluded.fs_url,
                   session_id = excluded.session_id,
                   xmpp_url = excluded.xmpp_url,
                   xmpp_password = excluded.xmpp_password,
                   xmpp_domain = excluded.xmpp_domain,
                   agent_type = excluded.agent_type,
                   partner_id = excluded.partner_id,
                   organization_id = excluded.organization_id,
                   access_to_service_desk = excluded.access_to_service_desk,
                   is_imported = excluded.is_imported,
                   user_surname = excluded.user_surname,
                   user_name = excluded.user_name,
                   user_patronymic = excluded.user_patronymic,
                   user_email = excluded.user_email,
                   user_post = excluded.user_post,
                   user_department = excluded.user_department,
                   user_phone = excluded.user_phone,
                   user_birthday = excluded.user_birthday,
                   organization_name = excluded.organization_name,
                   user_avatar_url = excluded.user_avatar_url",
                params![
                    session.router_url,
                    session.rest_url,
                    session.login,
                    "",
                    session.agent_id,
                    session.user_display_name,
                    "",
                    if session.remember_me { 1i32 } else { 0i32 },
                    session.fs_url,
                    session.session_id,
                    session.xmpp_url,
                    "",
                    session.xmpp_domain,
                    session.agent_type,
                    session.partner_id,
                    session.organization_id,
                    if session.access_to_service_desk { 1i32 } else { 0i32 },
                    if session.is_imported { 1i32 } else { 0i32 },
                    session.user_surname,
                    session.user_name,
                    session.user_patronymic,
                    session.user_email,
                    session.user_post,
                    session.user_department,
                    session.user_phone,
                    session.user_birthday,
                    session.organization_name,
                    session.user_avatar_url,
                ],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_session(&self) -> Result<Option<SessionState>, ConnectError> {
        self.conn
            .query_row(
                "SELECT router_url, rest_url, login, password_md5, agent_id, user_display_name,
                        token, remember_me, fs_url, session_id, xmpp_url, xmpp_password,
                        xmpp_domain, agent_type, partner_id, organization_id,
                        access_to_service_desk, is_imported,
                        user_surname, user_name, user_patronymic, user_email,
                        user_post, user_department, user_phone, user_birthday,
                        organization_name, user_avatar_url
                 FROM session WHERE id = 1",
                [],
                |row| {
                    Ok(SessionState {
                        router_url: row.get(0)?,
                        rest_url: row.get(1)?,
                        login: row.get(2)?,
                        password_md5: row.get(3)?,
                        agent_id: row.get(4)?,
                        user_display_name: row.get(5)?,
                        token: row.get(6)?,
                        remember_me: row.get::<_, i32>(7)? != 0,
                        fs_url: row.get(8)?,
                        session_id: row.get(9)?,
                        xmpp_url: row.get(10)?,
                        xmpp_password: row.get(11)?,
                        xmpp_domain: row.get(12)?,
                        agent_type: row.get(13)?,
                        partner_id: row.get(14)?,
                        organization_id: row.get(15)?,
                        access_to_service_desk: row.get::<_, i32>(16)? != 0,
                        is_imported: row.get::<_, i32>(17)? != 0,
                        user_surname: row.get(18)?,
                        user_name: row.get(19)?,
                        user_patronymic: row.get(20)?,
                        user_email: row.get(21)?,
                        user_post: row.get(22)?,
                        user_department: row.get(23)?,
                        user_phone: row.get(24)?,
                        user_birthday: row.get(25)?,
                        organization_name: row.get(26)?,
                        user_avatar_url: row.get(27)?,
                    })
                },
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    /// Scrubs any legacy plaintext credentials from the `session` table while
    /// preserving non-secret metadata columns.
    pub fn scrub_session_secrets(&self) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE session SET token = '', xmpp_password = '', password_md5 = '' WHERE id = 1",
                [],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn save_session_endpoints(&self, endpoints: &[HostCheckTarget]) -> Result<(), ConnectError> {
        let json = serde_json::to_string(endpoints)
            .map_err(|e| ConnectError::Storage(format!("serialize session_endpoints: {e}")))?;
        self.conn
            .execute(
                "UPDATE session SET session_endpoints_json = ?1 WHERE id = 1",
                params![json],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_session_endpoints(&self) -> Result<Vec<HostCheckTarget>, ConnectError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT session_endpoints_json FROM session WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let Some(json) = raw else {
            return Ok(Vec::new());
        };
        if json.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_str::<Vec<HostCheckTarget>>(&json).unwrap_or_default())
    }

    /// Persists the latest active sessions list for offline display fallback.
    /// Live bearer tokens are ALWAYS stripped before writing to SQLite so no
    /// session credentials are stored in plaintext.
    pub fn save_cached_active_sessions(
        &self,
        sessions: &[ActiveSessionResponse],
    ) -> Result<(), ConnectError> {
        let sanitized: Vec<ActiveSessionResponse> = sessions
            .iter()
            .map(|s| ActiveSessionResponse {
                token: String::new(),
                session_id: s.session_id.clone(),
                end_at: s.end_at.clone(),
                device_name: s.device_name.clone(),
                location_name: s.location_name.clone(),
                app_type: s.app_type,
            })
            .collect();
        let json = serde_json::to_string(&sanitized)
            .map_err(|e| ConnectError::Storage(format!("serialize active_sessions: {e}")))?;
        self.conn
            .execute(
                "UPDATE session SET active_sessions_json = ?1 WHERE id = 1",
                params![json],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_cached_active_sessions(&self) -> Result<Vec<ActiveSessionResponse>, ConnectError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT active_sessions_json FROM session WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let Some(json) = raw else {
            return Ok(Vec::new());
        };
        if json.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_str::<Vec<ActiveSessionResponse>>(&json).unwrap_or_default())
    }

    pub fn clear_cached_active_sessions(&self) -> Result<(), ConnectError> {
        self.conn
            .execute(
                "UPDATE session SET active_sessions_json = '[]' WHERE id = 1",
                [],
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn clear_session(&self) -> Result<(), ConnectError> {
        self.conn
            .execute("DELETE FROM session", [])
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn clear_session_and_cache(&self) -> Result<(), ConnectError> {
        self.conn
            .execute_batch(
                "DELETE FROM session;
                 DELETE FROM chats;
                 DELETE FROM messages;
                 DELETE FROM agents;
                 DELETE FROM support_lines;
                 DELETE FROM ticket_statuses;
                 DELETE FROM ticket_channels;
                 DELETE FROM ticket_kinds;
                 DELETE FROM ticket_types;
                 DELETE FROM tickets;
                 DELETE FROM ticket_history;
                 DELETE FROM ticket_files;",
            )
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        // Flush and truncate WAL, compact database via VACUUM so deleted rows
        // cannot remain in freelist pages or the -wal file on disk.
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        self.conn
            .execute_batch("VACUUM;")
            .map_err(|e| ConnectError::Storage(format!("vacuum: {e}")))?;
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    }

    pub fn upsert_agents(&mut self, agents: &[(String, String)]) -> Result<(), ConnectError> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO agents (id, display_name) VALUES (?1, ?2)
                     ON CONFLICT(id) DO UPDATE SET display_name = excluded.display_name",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for (id, name) in agents {
                if !id.is_empty() && !name.is_empty() {
                    stmt.execute(params![id, name])
                        .map_err(|e| ConnectError::Storage(e.to_string()))?;
                }
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn upsert_agents_with_avatars(
        &mut self,
        agents: &[(String, String, Option<String>)],
    ) -> Result<(), ConnectError> {
        if agents.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO agents (id, display_name, avatar_url) VALUES (?1, ?2, ?3)
                     ON CONFLICT(id) DO UPDATE SET
                        display_name = CASE WHEN excluded.display_name <> '' THEN excluded.display_name ELSE agents.display_name END,
                        avatar_url = COALESCE(excluded.avatar_url, agents.avatar_url)",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for (id, name, avatar_url) in agents {
                if !id.is_empty() && !name.is_empty() {
                    let clean_avatar = avatar_url
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    stmt.execute(params![id, name, clean_avatar])
                        .map_err(|e| ConnectError::Storage(e.to_string()))?;
                }
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn upsert_agents_with_meta(
        &mut self,
        agents: &[(String, String, Option<String>, Option<String>)],
    ) -> Result<(), ConnectError> {
        if agents.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO agents (id, display_name, avatar_url, birthday) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(id) DO UPDATE SET
                        display_name = CASE WHEN excluded.display_name <> '' THEN excluded.display_name ELSE agents.display_name END,
                        avatar_url = COALESCE(excluded.avatar_url, agents.avatar_url),
                        birthday = COALESCE(excluded.birthday, agents.birthday)",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for (id, name, avatar_url, birthday) in agents {
                if !id.is_empty() && !name.is_empty() {
                    let clean_avatar = avatar_url
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let clean_birthday = birthday
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    stmt.execute(params![id, name, clean_avatar, clean_birthday])
                        .map_err(|e| ConnectError::Storage(e.to_string()))?;
                }
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn load_agents_map(&self) -> Result<HashMap<String, String>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, display_name FROM agents")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut map = HashMap::new();
        for row in rows {
            let (id, name) = row.map_err(|e| ConnectError::Storage(e.to_string()))?;
            map.insert(id, name);
        }
        Ok(map)
    }

    pub fn load_agent_avatars_map(&self) -> Result<HashMap<String, String>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, avatar_url FROM agents WHERE avatar_url IS NOT NULL AND avatar_url <> ''")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut map = HashMap::new();
        for row in rows {
            let (id, url) = row.map_err(|e| ConnectError::Storage(e.to_string()))?;
            map.insert(id, url);
        }
        Ok(map)
    }

    pub fn upsert_support_lines(
        &mut self,
        lines: &[SupportLineSummary],
    ) -> Result<(), ConnectError> {
        if lines.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction()
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO support_lines (id, name, avatar_url, is_provided, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                        name = CASE WHEN excluded.name <> '' THEN excluded.name ELSE support_lines.name END,
                        avatar_url = COALESCE(excluded.avatar_url, support_lines.avatar_url),
                        is_provided = excluded.is_provided,
                        sort_order = excluded.sort_order",
                )
                .map_err(|e| ConnectError::Storage(e.to_string()))?;
            for (idx, line) in lines.iter().enumerate() {
                if !line.id.trim().is_empty() {
                    let clean_avatar = line
                        .avatar_url
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    stmt.execute(params![
                        line.id,
                        line.name,
                        clean_avatar,
                        if line.is_provided { 1i32 } else { 0i32 },
                        idx as i64,
                    ])
                    .map_err(|e| ConnectError::Storage(e.to_string()))?;
                }
            }
        }
        tx.commit()
            .map_err(|e| ConnectError::Storage(e.to_string()))
    }

    pub fn load_support_lines(&self) -> Result<Vec<SupportLineSummary>, ConnectError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, avatar_url, is_provided FROM support_lines ORDER BY sort_order ASC, name ASC")
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SupportLineSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    avatar_url: row.get(2)?,
                    is_provided: row.get::<_, i32>(3)? != 0,
                })
            })
            .map_err(|e| ConnectError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| ConnectError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

}
