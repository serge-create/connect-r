use crate::error::ConnectError;

use super::LocalStore;

const CURRENT_SCHEMA_VERSION: i32 = 8;

impl LocalStore {
    pub(super) fn init_schema(&self) -> Result<(), ConnectError> {
        let current_version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| ConnectError::Storage(format!("read user_version: {e}")))?;
        if current_version >= CURRENT_SCHEMA_VERSION {
            return Ok(());
        }

        self.conn
            .execute_batch(
                "
                CREATE TABLE IF NOT EXISTS session (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    router_url TEXT NOT NULL,
                    rest_url TEXT NOT NULL,
                    login TEXT NOT NULL,
                    password_md5 TEXT,
                    agent_id TEXT NOT NULL,
                    user_display_name TEXT NOT NULL,
                    token TEXT NOT NULL,
                    remember_me INTEGER NOT NULL DEFAULT 1,
                    fs_url TEXT NOT NULL DEFAULT '',
                    session_id TEXT NOT NULL DEFAULT '',
                    xmpp_url TEXT NOT NULL DEFAULT '',
                    xmpp_password TEXT NOT NULL DEFAULT '',
                    xmpp_domain TEXT NOT NULL DEFAULT '',
                    agent_type INTEGER NOT NULL DEFAULT 0,
                    partner_id TEXT,
                    organization_id TEXT,
                    access_to_service_desk INTEGER NOT NULL DEFAULT 0,
                    is_imported INTEGER NOT NULL DEFAULT 0,
                    user_surname TEXT NOT NULL DEFAULT '',
                    user_name TEXT NOT NULL DEFAULT '',
                    user_patronymic TEXT NOT NULL DEFAULT '',
                    user_email TEXT NOT NULL DEFAULT '',
                    user_post TEXT NOT NULL DEFAULT '',
                    user_department TEXT NOT NULL DEFAULT '',
                    user_phone TEXT NOT NULL DEFAULT '',
                    user_birthday TEXT NOT NULL DEFAULT '',
                    organization_name TEXT NOT NULL DEFAULT '',
                    user_avatar_url TEXT,
                    session_endpoints_json TEXT NOT NULL DEFAULT '[]',
                    active_sessions_json TEXT NOT NULL DEFAULT '[]'
                );

                CREATE TABLE IF NOT EXISTS agents (
                    id TEXT PRIMARY KEY,
                    display_name TEXT NOT NULL,
                    avatar_url TEXT,
                    birthday TEXT
                );

                CREATE TABLE IF NOT EXISTS support_lines (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    avatar_url TEXT,
                    is_provided INTEGER NOT NULL DEFAULT 0,
                    sort_order INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS chats (
                    chat_key TEXT PRIMARY KEY,
                    kind TEXT NOT NULL,
                    target_id TEXT NOT NULL,
                    line_id TEXT,
                    user_id TEXT,
                    title TEXT NOT NULL,
                    subtitle TEXT NOT NULL,
                    avatar_url TEXT,
                    last_message_id TEXT,
                    last_message_text TEXT NOT NULL,
                    last_message_time TEXT,
                    last_message_author_id TEXT,
                    last_message_author_name TEXT,
                    last_message_is_outgoing INTEGER NOT NULL DEFAULT 0,
                    last_message_read_time TEXT,
                    last_read_message_id TEXT,
                    last_message_type INTEGER,
                    last_message_raw TEXT,
                    member_count INTEGER,
                    unread_count INTEGER NOT NULL DEFAULT 0,
                    pinned_position INTEGER,
                    xmpp_domain TEXT,
                    notifications_enabled INTEGER NOT NULL DEFAULT 1,
                    birthday TEXT
                );

                CREATE TABLE IF NOT EXISTS messages (
                    chat_key TEXT NOT NULL,
                    id TEXT NOT NULL,
                    author_id TEXT NOT NULL,
                    author_name TEXT NOT NULL,
                    author_avatar_url TEXT,
                    text TEXT NOT NULL,
                    raw_message TEXT,
                    time TEXT NOT NULL,
                    read_time TEXT,
                    state TEXT NOT NULL,
                    msg_type INTEGER NOT NULL DEFAULT 1,
                    is_outgoing INTEGER NOT NULL DEFAULT 0,
                    file_id TEXT,
                    file_name TEXT,
                    file_url TEXT,
                    file_size INTEGER,
                    local_path TEXT,
                    is_edited INTEGER NOT NULL DEFAULT 0,
                    is_pinned INTEGER NOT NULL DEFAULT 0,
                    reply_to_id TEXT,
                    reply_preview TEXT,
                    forward_from TEXT,
                    reactions_json TEXT,
                    preview_url TEXT,
                    audio_duration INTEGER,
                    PRIMARY KEY (chat_key, id)
                );

                CREATE INDEX IF NOT EXISTS idx_messages_chat_time
                    ON messages (chat_key, time ASC);
                CREATE INDEX IF NOT EXISTS idx_messages_id
                    ON messages (id);

                CREATE TABLE IF NOT EXISTS ticket_statuses (
                    id TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    status_type TEXT NOT NULL,
                    next_statuses_json TEXT NOT NULL,
                    next_statuses_receiver_json TEXT NOT NULL,
                    is_deleted INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS ticket_channels (
                    id TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    channel_type TEXT NOT NULL,
                    is_default INTEGER NOT NULL DEFAULT 0,
                    is_deleted INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS ticket_kinds (
                    id TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    description TEXT,
                    type_ids_json TEXT NOT NULL,
                    line_ids_json TEXT NOT NULL,
                    is_deleted INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS ticket_types (
                    id TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    additional_fields_json TEXT NOT NULL,
                    is_deleted INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS tickets (
                    id TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    transaction_id TEXT NOT NULL,
                    support_line_id TEXT NOT NULL,
                    number TEXT NOT NULL,
                    creation_time TEXT NOT NULL,
                    update_time TEXT,
                    channel_id TEXT NOT NULL,
                    channel_name TEXT NOT NULL,
                    status_id TEXT NOT NULL,
                    status_name TEXT NOT NULL,
                    status_type TEXT NOT NULL,
                    kind_id TEXT NOT NULL,
                    kind_name TEXT NOT NULL,
                    type_id TEXT NOT NULL,
                    type_name TEXT NOT NULL,
                    initiator_id TEXT NOT NULL,
                    initiator_name TEXT NOT NULL,
                    counterpart_id TEXT NOT NULL,
                    counterpart_name TEXT NOT NULL,
                    executor_id TEXT NOT NULL,
                    executor_name TEXT NOT NULL,
                    author_id TEXT,
                    author_name TEXT,
                    summary TEXT NOT NULL,
                    description TEXT NOT NULL,
                    priority TEXT NOT NULL,
                    duration INTEGER NOT NULL DEFAULT 0,
                    deadline TEXT,
                    result TEXT,
                    additional_fields_json TEXT NOT NULL DEFAULT '[]',
                    is_subscribed INTEGER NOT NULL DEFAULT 0,
                    has_important_events INTEGER NOT NULL DEFAULT 0,
                    unread_count INTEGER NOT NULL DEFAULT 0,
                    last_read_time TEXT,
                    subscription_type TEXT
                );

                CREATE INDEX IF NOT EXISTS idx_tickets_creation
                    ON tickets (creation_time DESC);
                CREATE INDEX IF NOT EXISTS idx_tickets_update
                    ON tickets (update_time DESC);

                CREATE TABLE IF NOT EXISTS ticket_history (
                    ticket_id TEXT NOT NULL,
                    entry_key TEXT NOT NULL,
                    author_id TEXT NOT NULL,
                    author_name TEXT NOT NULL,
                    item_type TEXT NOT NULL,
                    changed_field TEXT,
                    change_time TEXT NOT NULL,
                    old_value TEXT,
                    new_value TEXT,
                    transaction_id TEXT,
                    message_id TEXT,
                    is_outgoing INTEGER NOT NULL DEFAULT 0,
                    is_edited INTEGER NOT NULL DEFAULT 0,
                    is_deleted INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (ticket_id, entry_key)
                );

                CREATE INDEX IF NOT EXISTS idx_ticket_history_time
                    ON ticket_history (ticket_id, change_time ASC);

                CREATE TABLE IF NOT EXISTS ticket_files (
                    id TEXT NOT NULL,
                    ticket_id TEXT NOT NULL,
                    author_id TEXT NOT NULL,
                    hash TEXT NOT NULL,
                    name TEXT NOT NULL,
                    size INTEGER NOT NULL DEFAULT 0,
                    uploaded_at TEXT NOT NULL,
                    preview_url TEXT,
                    url TEXT NOT NULL,
                    local_path TEXT,
                    PRIMARY KEY (ticket_id, id)
                );

                CREATE INDEX IF NOT EXISTS idx_ticket_files_ticket
                    ON ticket_files (ticket_id);
                ",
            )
            .map_err(|e| ConnectError::Storage(format!("init_schema: {e}")))?;

        // Migrations for databases created by earlier versions.
        self.ensure_column("session", "fs_url", "fs_url TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("session", "session_id", "session_id TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("session", "xmpp_url", "xmpp_url TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("session", "xmpp_password", "xmpp_password TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("session", "xmpp_domain", "xmpp_domain TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("session", "agent_type", "agent_type INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("session", "partner_id", "partner_id TEXT")?;
        self.ensure_column("session", "organization_id", "organization_id TEXT")?;
        self.ensure_column(
            "session",
            "access_to_service_desk",
            "access_to_service_desk INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column(
            "session",
            "is_imported",
            "is_imported INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column(
            "session",
            "user_surname",
            "user_surname TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_name",
            "user_name TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_patronymic",
            "user_patronymic TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_email",
            "user_email TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_post",
            "user_post TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_department",
            "user_department TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_phone",
            "user_phone TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "user_birthday",
            "user_birthday TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "session",
            "organization_name",
            "organization_name TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column("session", "user_avatar_url", "user_avatar_url TEXT")?;
        self.ensure_column("messages", "file_id", "file_id TEXT")?;
        self.ensure_column("messages", "file_name", "file_name TEXT")?;
        self.ensure_column("messages", "file_url", "file_url TEXT")?;
        self.ensure_column("messages", "file_size", "file_size INTEGER")?;
        self.ensure_column("messages", "local_path", "local_path TEXT")?;
        self.ensure_column("chats", "xmpp_domain", "xmpp_domain TEXT")?;
        self.ensure_column("messages", "is_edited", "is_edited INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("messages", "is_pinned", "is_pinned INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("messages", "reply_to_id", "reply_to_id TEXT")?;
        self.ensure_column("messages", "reply_preview", "reply_preview TEXT")?;
        self.ensure_column("messages", "forward_from", "forward_from TEXT")?;
        self.ensure_column("messages", "reactions_json", "reactions_json TEXT")?;
        self.ensure_column("messages", "preview_url", "preview_url TEXT")?;
        self.ensure_column("messages", "audio_duration", "audio_duration INTEGER")?;
        self.ensure_column("agents", "avatar_url", "avatar_url TEXT")?;
        self.ensure_column("chats", "last_message_author_id", "last_message_author_id TEXT")?;
        self.ensure_column("chats", "last_message_author_name", "last_message_author_name TEXT")?;
        self.ensure_column(
            "chats",
            "last_message_is_outgoing",
            "last_message_is_outgoing INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column("chats", "last_message_read_time", "last_message_read_time TEXT")?;
        self.ensure_column("chats", "last_read_message_id", "last_read_message_id TEXT")?;
        self.ensure_column("chats", "last_message_type", "last_message_type INTEGER")?;
        self.ensure_column("chats", "last_message_raw", "last_message_raw TEXT")?;
        self.ensure_column("chats", "member_count", "member_count INTEGER")?;
        self.ensure_column("messages", "author_avatar_url", "author_avatar_url TEXT")?;
        self.ensure_column("messages", "raw_message", "raw_message TEXT")?;
        self.ensure_column(
            "support_lines",
            "sort_order",
            "sort_order INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column(
            "session",
            "session_endpoints_json",
            "session_endpoints_json TEXT NOT NULL DEFAULT '[]'",
        )?;
        self.ensure_column(
            "session",
            "active_sessions_json",
            "active_sessions_json TEXT NOT NULL DEFAULT '[]'",
        )?;
        self.ensure_column("agents", "birthday", "birthday TEXT")?;
        self.ensure_column(
            "chats",
            "notifications_enabled",
            "notifications_enabled INTEGER NOT NULL DEFAULT 1",
        )?;
        self.ensure_column("chats", "birthday", "birthday TEXT")?;
        self.ensure_ticket_files_composite_pk()?;
        self.conn
            .pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)
            .map_err(|e| ConnectError::Storage(format!("set user_version: {e}")))?;
        Ok(())
    }

    /// Migrates legacy `ticket_files (id PRIMARY KEY)` to composite `PRIMARY KEY (ticket_id, id)`
    /// so deduplicated file IDs shared across multiple tickets do not overwrite each other.
    fn ensure_ticket_files_composite_pk(&self) -> Result<(), ConnectError> {
        let mut stmt = self
            .conn
            .prepare("PRAGMA table_info(ticket_files)")
            .map_err(|e| ConnectError::Storage(format!("table_info(ticket_files): {e}")))?;
        let pk_cols: Vec<(String, i32)> = stmt
            .query_map([], |row| Ok((row.get::<_, String>(1)?, row.get::<_, i32>(5)?)))
            .map_err(|e| ConnectError::Storage(e.to_string()))?
            .filter_map(Result::ok)
            .filter(|(_, pk)| *pk > 0)
            .collect();
        let has_composite = pk_cols.iter().any(|(c, _)| c == "ticket_id")
            && pk_cols.iter().any(|(c, _)| c == "id");
        if has_composite || pk_cols.is_empty() {
            return Ok(());
        }
        self.conn
            .execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE ticket_files_new (
                     id TEXT NOT NULL,
                     ticket_id TEXT NOT NULL,
                     author_id TEXT NOT NULL,
                     hash TEXT NOT NULL,
                     name TEXT NOT NULL,
                     size INTEGER NOT NULL DEFAULT 0,
                     uploaded_at TEXT NOT NULL,
                     preview_url TEXT,
                     url TEXT NOT NULL,
                     local_path TEXT,
                     PRIMARY KEY (ticket_id, id)
                 );
                 INSERT OR REPLACE INTO ticket_files_new (
                     id, ticket_id, author_id, hash, name, size,
                     uploaded_at, preview_url, url, local_path
                 )
                 SELECT id, ticket_id, author_id, hash, name, size,
                        uploaded_at, preview_url, url, local_path
                 FROM ticket_files;
                 DROP TABLE ticket_files;
                 ALTER TABLE ticket_files_new RENAME TO ticket_files;
                 CREATE INDEX IF NOT EXISTS idx_ticket_files_ticket
                     ON ticket_files (ticket_id);
                 COMMIT;",
            )
            .map_err(|e| {
                let _ = self.conn.execute_batch("ROLLBACK;");
                ConnectError::Storage(format!("migrate ticket_files composite pk: {e}"))
            })?;
        Ok(())
    }

    fn ensure_column(&self, table: &str, column: &str, ddl: &str) -> Result<(), ConnectError> {
        let mut stmt = self
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|e| ConnectError::Storage(format!("table_info({table}): {e}")))?;
        let names: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| ConnectError::Storage(e.to_string()))?
            .filter_map(Result::ok)
            .collect();
        if !names.iter().any(|n| n == column) {
            self.conn
                .execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {ddl}"))
                .map_err(|e| ConnectError::Storage(format!("add column {table}.{column}: {e}")))?;
        }
        Ok(())
    }

}
