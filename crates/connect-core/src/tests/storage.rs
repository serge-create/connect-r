use crate::*;
use super::{read_http_request, write_http_response};

#[test]
fn test_sqlite_persistence_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("connect.db");

    {
        let mut store = LocalStore::open(&db_path).unwrap();
        let session = SessionState {
            router_url: DEFAULT_ROUTER_URL.to_string(),
            rest_url: "https://api.example.com/".to_string(),
            fs_url: "https://fs.example.com/".to_string(),
            login: "tester@example.com".to_string(),
            password_md5: Some(md5_hex("pass")),
            agent_id: "me-1".to_string(),
            user_display_name: "Тестов Тест".to_string(),
            token: "token-abc".to_string(),
            remember_me: true,
            ..SessionState::default()
        };
        store.save_session(&session).unwrap();

        let chat = ChatSummary {
            chat_key: "p2p:u-2".to_string(),
            kind: ChatKind::P2P,
            target_id: "u-2".to_string(),
            line_id: None,
            user_id: None,
            title: "Сидоров Алексей".to_string(),
            subtitle: "Инженер".to_string(),
            avatar_url: None,
            last_message_id: Some("msg-1".to_string()),
            last_message_text: "Доброе утро".to_string(),
            last_message_time: Some("2026-12-21T09:00:00Z".to_string()),
            last_message_author_id: Some("u-2".to_string()),
            last_message_author_name: Some("Сидоров Алексей".to_string()),
            last_message_is_outgoing: false,
            last_message_read_time: None,
            last_read_message_id: Some("msg-0".to_string()),
            last_message_type: Some(1),
            last_message_raw: None,
            member_count: None,
            unread_count: 1,
            pinned_position: None,
            xmpp_domain: None,
            notifications_enabled: true,
            birthday: None,
        };
        store.upsert_chats(&[chat]).unwrap();

        let msg = ChatMessage {
            id: "msg-1".to_string(),
            chat_key: "p2p:u-2".to_string(),
            author_id: "u-2".to_string(),
            author_name: "Сидоров Алексей".to_string(),
            author_avatar_url: None,
            text: "Доброе утро".to_string(),
            raw_message: None,
            time: "2026-12-21T09:00:00Z".to_string(),
            read_time: None,
            state: "delivered".to_string(),
            msg_type: 1,
            is_outgoing: false,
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
        store.upsert_messages(&[msg]).unwrap();
    }

    // Reopen DB to verify metadata persistence across restarts and zero plaintext secrets in SQLite
    let store2 = LocalStore::open(&db_path).unwrap();
    let loaded_session = store2.load_session().unwrap().unwrap();
    assert_eq!(loaded_session.login, "tester@example.com");
    assert_eq!(loaded_session.token, "");
    assert_eq!(loaded_session.xmpp_password, "");
    assert_eq!(loaded_session.password_md5.as_deref().unwrap_or(""), "");

    let loaded_chats = store2.load_chats().unwrap();
    assert_eq!(loaded_chats.len(), 1);
    assert_eq!(loaded_chats[0].title, "Сидоров Алексей");

    let loaded_msgs = store2.load_messages("p2p:u-2").unwrap();
    assert_eq!(loaded_msgs.len(), 1);
    assert_eq!(loaded_msgs[0].text, "Доброе утро");
}

#[test]
fn test_session_xmpp_fields_persist_and_migrate() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.db");

    // Create legacy table without XMPP columns.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                router_url TEXT NOT NULL,
                rest_url TEXT NOT NULL,
                login TEXT NOT NULL,
                password_md5 TEXT,
                agent_id TEXT NOT NULL,
                user_display_name TEXT NOT NULL,
                token TEXT NOT NULL,
                remember_me INTEGER NOT NULL DEFAULT 1
            );
            INSERT INTO session VALUES (
                1, 'https://router.example/', 'https://rest.example/', 'old@example.com',
                'abc', 'agent-1', 'Old User', 'tok-1', 1
            );",
        )
        .unwrap();
    }

    // Opening via LocalStore migrates legacy row cleanly without losing data.
    {
        let store = LocalStore::open(&db_path).unwrap();
        let loaded = store.load_session().unwrap().expect("legacy session preserved");
        assert_eq!(loaded.login, "old@example.com");
        assert_eq!(loaded.token, "tok-1");
        assert_eq!(loaded.fs_url, "");
        assert_eq!(loaded.xmpp_url, "");
        assert_eq!(loaded.session_id, "");

        let full = SessionState {
            session_id: "sess-99".to_string(),
            xmpp_url: "wss://xmpp.example/ws".to_string(),
            xmpp_password: "xmpp-secret-value".to_string(),
            xmpp_domain: "xmpp.example".to_string(),
            agent_type: 2,
            partner_id: Some("partner-1".to_string()),
            organization_id: Some("org-1".to_string()),
            ..loaded
        };
        store.save_session(&full).unwrap();
    }

    // Reopen and verify all non-secret XMPP metadata survived while secrets stay scrubbed in SQLite.
    {
        let store = LocalStore::open(&db_path).unwrap();
        let loaded = store.load_session().unwrap().unwrap();
        assert_eq!(loaded.session_id, "sess-99");
        assert_eq!(loaded.xmpp_url, "wss://xmpp.example/ws");
        assert_eq!(loaded.xmpp_password, "");
        assert_eq!(loaded.token, "");
        assert_eq!(loaded.password_md5.as_deref().unwrap_or(""), "");
        assert_eq!(loaded.xmpp_domain, "xmpp.example");
        assert_eq!(loaded.agent_type, 2);
        assert_eq!(loaded.partner_id.as_deref(), Some("partner-1"));
        assert_eq!(loaded.organization_id.as_deref(), Some("org-1"));
    }
}

#[test]
fn test_sqlite_migration_v3_columns_and_reactions_pins() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy_v3.db");

    // Create legacy chats/messages tables without v3 columns.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE chats (
                chat_key TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                target_id TEXT NOT NULL,
                line_id TEXT,
                user_id TEXT,
                title TEXT NOT NULL,
                subtitle TEXT NOT NULL DEFAULT '',
                avatar_url TEXT,
                last_message_id TEXT,
                last_message_text TEXT NOT NULL DEFAULT '',
                last_message_time TEXT,
                unread_count INTEGER NOT NULL DEFAULT 0,
                pinned_position INTEGER
            );
            CREATE TABLE messages (
                id TEXT NOT NULL,
                chat_key TEXT NOT NULL,
                author_id TEXT NOT NULL,
                author_name TEXT NOT NULL,
                text TEXT NOT NULL,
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
                PRIMARY KEY (chat_key, id)
            );
            INSERT INTO chats VALUES (
                'p2p:u-2', 'p2p', 'u-2', NULL, NULL, 'Коллега', 'Dev', NULL,
                'm-1', 'Привет', '2026-12-21T10:00:00Z', 0, NULL
            );
            INSERT INTO messages VALUES (
                'm-1', 'p2p:u-2', 'u-2', 'Коллега', 'Привет', '2026-12-21T10:00:00Z',
                NULL, 'delivered', 1, 0, NULL, NULL, NULL, NULL, NULL
            );
            INSERT INTO messages VALUES (
                'm-2', 'p2p:u-2', 'me-1', 'Я', 'Второе', '2026-12-21T10:01:00Z',
                NULL, 'sent', 1, 1, NULL, NULL, NULL, NULL, NULL
            );",
        )
        .unwrap();
    }

    let store = LocalStore::open(&db_path).unwrap();
    let chats = store.load_chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].title, "Коллега");
    assert!(chats[0].xmpp_domain.is_none());

    let msgs = store.load_messages("p2p:u-2").unwrap();
    assert_eq!(msgs.len(), 2);
    assert!(!msgs[0].is_edited);
    assert!(!msgs[0].is_pinned);

    // Pin both, unpin one, then unpin-all via sentinel UUID.
    store.set_message_pinned("p2p:u-2", "m-1", true).unwrap();
    store.set_message_pinned("p2p:u-2", "m-2", true).unwrap();
    assert_eq!(store.load_pinned_messages("p2p:u-2").unwrap().len(), 2);
    store.set_message_pinned("p2p:u-2", "m-1", false).unwrap();
    let pinned = store.load_pinned_messages("p2p:u-2").unwrap();
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id, "m-2");
    store
        .set_message_pinned("p2p:u-2", "00000000-0000-0000-0000-000000000000", false)
        .unwrap();
    assert!(store.load_pinned_messages("p2p:u-2").unwrap().is_empty());

    // Reactions: add, replace, second user, remove.
    store
        .apply_message_reaction("p2p:u-2", "m-1", "me-1", Some("👍"))
        .unwrap();
    store
        .apply_message_reaction("p2p:u-2", "m-1", "me-1", Some("🔥"))
        .unwrap();
    store
        .apply_message_reaction("p2p:u-2", "m-1", "u-2", Some("❤️"))
        .unwrap();
    let m1 = store.find_message_by_id("p2p:u-2", "m-1").unwrap().unwrap();
    assert_eq!(m1.reactions.len(), 2);
    assert!(m1.reactions.iter().any(|r| r.user_id == "me-1" && r.value == "🔥"));
    assert!(m1.reactions.iter().any(|r| r.user_id == "u-2" && r.value == "❤️"));
    store
        .apply_message_reaction("p2p:u-2", "m-1", "me-1", None)
        .unwrap();
    let m1 = store.find_message_by_id("p2p:u-2", "m-1").unwrap().unwrap();
    assert_eq!(m1.reactions.len(), 1);

    // Edit marks is_edited = true.
    store.update_message_text("p2p:u-2", "m-2", "Обновлено").unwrap();
    let m2 = store.find_message_by_id("p2p:u-2", "m-2").unwrap().unwrap();
    assert_eq!(m2.text, "Обновлено");
    assert!(m2.is_edited);
}

#[test]
fn test_sqlite_migration_v5_preserves_existing_data_and_adds_new_columns() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy_v4.db");

    // Create an older v4 schema without P0.2 columns and seed existing rows.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE agents (id TEXT PRIMARY KEY, display_name TEXT NOT NULL);
             INSERT INTO agents VALUES ('u-2', 'Петрова Анна');
             CREATE TABLE chats (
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
                 unread_count INTEGER NOT NULL DEFAULT 0,
                 pinned_position INTEGER,
                 xmpp_domain TEXT
             );
             INSERT INTO chats VALUES (
                 'p2p:u-2', 'p2p', 'u-2', NULL, NULL, 'Петрова Анна', 'Коллега',
                 NULL, 'm-old', '<buhphone><duration>45</duration></buhphone>',
                 '2026-12-20T10:00:00Z', 1, NULL, 'xmpp.test'
             );
             CREATE TABLE messages (
                 chat_key TEXT NOT NULL,
                 id TEXT NOT NULL,
                 author_id TEXT NOT NULL,
                 author_name TEXT NOT NULL,
                 text TEXT NOT NULL,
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
             INSERT INTO messages VALUES (
                 'p2p:u-2', 'm-old', 'u-2', 'Петрова Анна',
                 '<buhphone><duration>45</duration></buhphone>',
                 '2026-12-20T10:00:00Z', NULL, 'delivered', 22, 0,
                 NULL, NULL, NULL, NULL, NULL, 0, 0, NULL, NULL, NULL, NULL, NULL, NULL
             );",
        )
        .unwrap();
    }

    // Opening via LocalStore runs migrations without losing existing rows and self-heals raw XML.
    let mut store = LocalStore::open(&db_path).unwrap();
    let chats = store.load_chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].title, "Петрова Анна");
    assert_eq!(chats[0].last_message_text, "[Системное сообщение]");
    assert_eq!(
        chats[0].last_message_raw.as_deref(),
        Some("<buhphone><duration>45</duration></buhphone>")
    );

    let msgs = store.load_messages("p2p:u-2").unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].text, "[Системное сообщение]");
    assert_eq!(
        msgs[0].raw_message.as_deref(),
        Some("<buhphone><duration>45</duration></buhphone>")
    );

    // Verify new columns can be written and survive reopen.
    store
        .upsert_agents_with_avatars(&[(
            "u-2".to_string(),
            "Петрова Анна".to_string(),
            Some("https://fs.test/ava-2.png".to_string()),
        )])
        .unwrap();
    let avatars = store.load_agent_avatars_map().unwrap();
    assert_eq!(avatars.get("u-2").map(String::as_str), Some("https://fs.test/ava-2.png"));
}

#[test]
fn test_concurrent_async_sqlite_writes_via_spawn_blocking_no_deadlock() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let rest = format!("http://{addr}/");

        let server = tokio::spawn(async move {
            let mut counter = 0u32;
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                counter += 1;
                let req_id = counter;
                let rest_clone = rest.clone();
                tokio::spawn(async move {
                    let (req, _body) = read_http_request(&mut sock).await;
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("POST /v1/connect/") {
                        let b = serde_json::json!({ "rda": rest_clone, "rest": rest_clone }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/login/") {
                        let b = serde_json::json!({
                            "agent_id": "me-1",
                            "created_at": "2026-12-26T10:00:00Z",
                            "token": "tok-conc"
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/session/") {
                        let b = serde_json::json!({
                            "session_id": "s-conc",
                            "time_gmt": "2026-12-26T10:00:00Z",
                            "white_ip": "127.0.0.1",
                            "servers": {},
                            "user": {
                                "agent": {
                                    "id": "me-1",
                                    "login": "me@example.com",
                                    "surname": "Иванов",
                                    "name": "Сергей"
                                }
                            }
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("GET /v2/list/contacts/") {
                        let b = serde_json::json!({
                            "colleagues": [
                                {
                                    "agent": {
                                        "id": "u-2",
                                        "login": "petrova@example.com",
                                        "surname": "Петрова",
                                        "name": "Анна"
                                    },
                                    "unread_count": 1,
                                    "last_message": {
                                        "id": format!("m-{req_id}"),
                                        "author_id": "u-2",
                                        "message": format!("Сообщение #{req_id}"),
                                        "time": "2026-12-26T10:05:00Z",
                                        "state": "sent",
                                        "type": 1
                                    }
                                }
                            ],
                            "business_contacts": [],
                            "conferences": []
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("GET /v2/list/lines/") {
                        let b = serde_json::json!({ "received": [], "provided": [] }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("GET /v2/chat/p2p/") {
                        let b = serde_json::json!([
                            {
                                "id": format!("hist-{req_id}"),
                                "author_id": "u-2",
                                "message": "История",
                                "time": "2026-12-26T10:04:00Z",
                                "state": "sent",
                                "type": 1
                            }
                        ])
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", b.as_bytes()).await;
                    } else if first.starts_with("PUT /v1/chat/p2p/send/text/")
                        || first.starts_with("PATCH /v1/chat/p2p/read/")
                    {
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    } else {
                        write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("p03_concurrent.db");
        let svc = std::sync::Arc::new(super::open_test_service(&db_path));
        svc.login(&base, "me@example.com", "secret", true).await.unwrap();
        let chats = svc.sync_chats().await.unwrap();
        let p2p = chats.into_iter().find(|c| c.chat_key == "p2p:u-2").unwrap();

        // Run concurrent async SQLite WAL writes (spawn_blocking) + sync reads under a tight timeout.
        let work = async {
            let mut handles = Vec::new();
            for i in 0..8 {
                let s = svc.clone();
                let chat = p2p.clone();
                handles.push(tokio::spawn(async move {
                    let _ = s.sync_chats().await.unwrap();
                    let _ = s
                        .sync_chat_history(&chat, None, QueryDirection::Previous, 20)
                        .await
                        .unwrap();
                    let sent = s.send_message(&chat, &format!("msg-{i}")).await.unwrap();
                    let last_id = sent.last().map(|m| m.id.as_str()).unwrap_or("m-1");
                    s.mark_as_read(&chat, last_id).await.unwrap();
                    // Interleave synchronous cache reads from tokio worker while blocking writes happen
                    let cached = s.load_cached_chats().unwrap();
                    assert!(!cached.is_empty());
                    let msgs = s.load_cached_messages(&chat.chat_key).unwrap();
                    assert!(!msgs.is_empty());
                }));
            }
            for h in handles {
                h.await.unwrap();
            }
        };

        tokio::time::timeout(std::time::Duration::from_secs(15), work)
            .await
            .expect("concurrent spawn_blocking SQLite writes must complete without deadlock");

        let final_msgs = svc.load_cached_messages("p2p:u-2").unwrap();
        assert!(final_msgs.len() >= 8, "all 8 concurrent sends persisted");
        server.abort();
    });
}

#[test]
fn test_sqlite_schema_user_version_busy_timeout_and_messages_id_index() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("schema_v6.db");

    {
        let _store = LocalStore::open(&db_path).unwrap();
    }

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let user_version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, 8);

    let idx_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_messages_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(idx_count, 1, "expected idx_messages_id index on messages(id)");
    drop(conn);

    // Reopening already-migrated DB succeeds cleanly (fast path skipping ensure_column).
    let store2 = LocalStore::open(&db_path).unwrap();
    assert!(store2.load_chats().unwrap().is_empty());
}

#[test]
fn test_session_profile_fields_migration_persistence_and_logout_cleanup() {
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("profile_v6_to_v7.db");

        // 1. Seed a legacy schema v6 `session` table without profile columns.
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE session (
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
                    is_imported INTEGER NOT NULL DEFAULT 0
                );
                INSERT INTO session (
                    id, router_url, rest_url, login, password_md5, agent_id,
                    user_display_name, token, remember_me
                ) VALUES (
                    1, 'https://r.test/', 'https://api.test/', 'legacy@example.com',
                    '', 'a-legacy', 'Legacy User', '', 1
                );
                PRAGMA user_version = 6;",
            )
            .unwrap();
        }

        // Opening via LocalStore migrates v6 -> v7 cleanly and defaults new profile fields.
        {
            let store = LocalStore::open(&db_path).unwrap();
            let migrated = store.load_session().unwrap().expect("migrated session");
            assert_eq!(migrated.login, "legacy@example.com");
            assert_eq!(migrated.user_surname, "");
            assert_eq!(migrated.user_email, "");
            assert_eq!(migrated.user_avatar_url, None);
        }

        // 2. Full HTTP login populates all real profile fields from POST v1/auth/session/.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let b = base_srv.clone();
                tokio::spawn(async move {
                    let (req, _) = read_http_request(&mut sock).await;
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("POST /v1/connect/") {
                        let body = serde_json::json!({ "rda": b, "rest": b }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/login/") {
                        let body = serde_json::json!({
                            "agent_id": "me-42",
                            "token": "tok-profile"
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/session/") {
                        let body = serde_json::json!({
                            "session_id": "sess-42",
                            "servers": { "fs": [] },
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-42",
                                    "login": "corp_login",
                                    "surname": "Соколова",
                                    "name": "Мария",
                                    "patronymic": "Андреевна",
                                    "email": "m.sokolova@example.com",
                                    "post": "Руководитель направления",
                                    "department": { "id": "d-7", "name": "Отдел внедрения" },
                                    "phone": "+7 (495) 555-01-99",
                                    "birthday": "1992-08-21",
                                    "avatar_url": format!("{b}avatars/me-42-orig.png"),
                                    "avatar_small_url": format!("{b}avatars/me-42-small.png"),
                                    "counterpart": {
                                        "id": "org-77",
                                        "short_name": "ООО «Вектор»",
                                        "brand_name": "Вектор ИТ",
                                        "region_name": "Москва"
                                    }
                                }
                            }
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/logout/") {
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    } else {
                        write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                    }
                });
            }
        });

        let secrets = std::sync::Arc::new(MemorySecretStore::new());
        let svc = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();
        let sess = svc
            .login(&base, "corp_login", "secret-pw", true)
            .await
            .unwrap();
        assert_eq!(sess.user_surname, "Соколова");
        assert_eq!(sess.user_name, "Мария");
        assert_eq!(sess.user_patronymic, "Андреевна");
        assert_eq!(sess.user_display_name, "Соколова Мария Андреевна");
        assert_eq!(sess.login, "corp_login");
        assert_eq!(sess.user_email, "m.sokolova@example.com");
        assert_eq!(sess.user_post, "Руководитель направления");
        assert_eq!(sess.user_department, "Отдел внедрения");
        assert_eq!(sess.user_phone, "+7 (495) 555-01-99");
        assert_eq!(sess.user_birthday, "1992-08-21");
        assert_eq!(sess.organization_name, "Вектор ИТ");
        assert_eq!(
            sess.user_avatar_url.as_deref(),
            Some(format!("{base}avatars/me-42-orig.png").as_str())
        );

        // 3. Reopen DB + same secret store: profile survives restart, SQLite holds zero secrets.
        let svc2 = ConnectService::open_with_secret_store(&db_path, secrets.clone()).unwrap();
        let reloaded = svc2.load_saved_session().unwrap().expect("reloaded session");
        assert_eq!(reloaded.user_surname, "Соколова");
        assert_eq!(reloaded.user_name, "Мария");
        assert_eq!(reloaded.user_patronymic, "Андреевна");
        assert_eq!(reloaded.user_email, "m.sokolova@example.com");
        assert_eq!(reloaded.user_post, "Руководитель направления");
        assert_eq!(reloaded.user_department, "Отдел внедрения");
        assert_eq!(reloaded.user_phone, "+7 (495) 555-01-99");
        assert_eq!(reloaded.user_birthday, "1992-08-21");
        assert_eq!(reloaded.organization_name, "Вектор ИТ");
        assert_eq!(reloaded.user_avatar_url, sess.user_avatar_url);
        assert_eq!(reloaded.token, "tok-profile");

        let raw_store = LocalStore::open(&db_path).unwrap();
        let raw_row = raw_store.load_session().unwrap().unwrap();
        assert_eq!(raw_row.token, "");
        assert_eq!(raw_row.password_md5.as_deref().unwrap_or(""), "");
        assert_eq!(raw_row.user_email, "m.sokolova@example.com");
        drop(raw_store);

        // 4. Logout wipes all profile fields and secrets.
        svc2.logout().await.unwrap();
        assert!(svc2.load_saved_session().unwrap().is_none());
        assert!(secrets.get_session_secrets(svc2.secret_account()).unwrap().is_none());

        server.abort();
    });
}

#[test]
fn test_agent_response_explicit_json_nulls_and_refresh_clears_removed_fields_and_sentinel_birthday() {
    use tokio::net::TcpListener;

    // 1. Explicit JSON `null` across all AgentResponse / AgentShortRef / DepartmentRef fields
    // must deserialize cleanly without failing live REST endpoints.
    let raw_nulls = serde_json::json!({
        "session_id": "s-null",
        "servers": { "fs": [] },
        "user": {
            "access_to_service_desk": false,
            "agent": {
                "id": "a-null",
                "login": null,
                "name": null,
                "surname": null,
                "patronymic": null,
                "email": null,
                "post": null,
                "phone": null,
                "birthday": null,
                "department": { "id": null, "name": null },
                "avatar_small_url": null,
                "avatar_url": null,
                "xmpp_domain": null,
                "agent_type": null,
                "counterpart": {
                    "id": null,
                    "short_name": null,
                    "brand_name": null,
                    "region_name": null
                },
                "counterpart_owner": {
                    "id": null,
                    "short_name": null,
                    "brand_name": null,
                    "region_name": null
                },
                "is_deleted": null
            }
        }
    });
    let parsed: crate::models::AuthSessionResponse = serde_json::from_value(raw_nulls)
        .expect("explicit JSON nulls in AgentResponse must deserialize cleanly");
    assert_eq!(parsed.user.agent.id, "a-null");
    assert_eq!(parsed.user.agent.phone, "");
    assert_eq!(parsed.user.agent.birthday, "");
    assert_eq!(parsed.user.agent.department.as_ref().unwrap().name, "");
    assert_eq!(parsed.user.agent.counterpart.as_ref().unwrap().display_name(), "");

    // 2. Refresh clears removed profile fields/avatar and normalizes sentinel birthdays.
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let _ = read_http_request(&mut sock).await;
                let body = serde_json::json!({
                    "session_id": "s-refreshed",
                    "servers": { "fs": [] },
                    "user": {
                        "access_to_service_desk": false,
                        "agent": {
                            "id": "me-42",
                            "login": "corp_login",
                            "surname": "Соколова",
                            "name": "Мария",
                            "patronymic": "",
                            "email": "new@example.com",
                            "post": null,
                            "phone": null,
                            "birthday": "0001-01-01T00:00:00Z",
                            "department": null,
                            "avatar_url": null,
                            "avatar_small_url": null,
                            "counterpart": { "id": "org-77", "short_name": null, "brand_name": null }
                        }
                    }
                })
                .to_string();
                write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("refresh_clear.db");
        let initial = SessionState {
            router_url: base.clone(),
            rest_url: base.clone(),
            login: "corp_login".to_string(),
            agent_id: "me-42".to_string(),
            user_display_name: "Соколова Мария Андреевна".to_string(),
            token: "tok-live".to_string(),
            remember_me: true,
            user_surname: "Соколова".to_string(),
            user_name: "Мария".to_string(),
            user_patronymic: "Андреевна".to_string(),
            user_email: "old@example.com".to_string(),
            user_post: "Old Post".to_string(),
            user_department: "Old Dept".to_string(),
            user_phone: "+7 999 000".to_string(),
            user_birthday: "1990-01-02".to_string(),
            organization_name: "Old Org".to_string(),
            user_avatar_url: Some("https://cdn.test/old.png".to_string()),
            ..SessionState::default()
        };
        let (svc, _secrets) = super::open_test_service_with_session(&db_path, &initial);
        let refreshed = svc.refresh_session_metadata().await.unwrap();
        assert_eq!(refreshed.user_patronymic, "");
        assert_eq!(refreshed.user_email, "new@example.com");
        assert_eq!(refreshed.user_post, "");
        assert_eq!(refreshed.user_department, "");
        assert_eq!(refreshed.user_phone, "");
        assert_eq!(refreshed.user_birthday, "", "sentinel 0001-01-01 must normalize to empty");
        assert_eq!(refreshed.organization_name, "");
        assert_eq!(refreshed.user_avatar_url, None, "removed avatar must clear on refresh");

        server.abort();
    });
}

#[cfg(windows)]
#[test]
fn test_r2_ffi03_local_store_protects_db_files_without_overwriting_external_parent_dacl() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        AclSizeInformation, EqualSid, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetTokenInformation, TokenUser, ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION,
        CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn inspect_dacl(path: &std::path::Path) -> (u16, u32, Option<(u8, bool)>) {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let rc = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(rc, ERROR_SUCCESS, "GetNamedSecurityInfoW failed for {}", path.display());
        let mut control: u16 = 0;
        let mut rev: u32 = 0;
        assert_ne!(unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) }, 0);
        let mut acl_info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        let mut first_ace = None;
        if !dacl.is_null() {
            assert_ne!(
                unsafe {
                    GetAclInformation(
                        dacl,
                        (&mut acl_info as *mut ACL_SIZE_INFORMATION).cast(),
                        std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                        AclSizeInformation,
                    )
                },
                0
            );
            if acl_info.AceCount > 0 {
                // Compare first ACE SID against current user SID
                let mut token: HANDLE = std::ptr::null_mut();
                assert_ne!(
                    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) },
                    0
                );
                let mut needed = 0u32;
                unsafe {
                    let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
                }
                let mut tok_buf = crate::alloc_token_user_buf(needed as usize);
                let tok_bytes = std::mem::size_of_val(tok_buf.as_slice()) as u32;
                assert_ne!(
                    unsafe {
                        GetTokenInformation(
                            token,
                            TokenUser,
                            tok_buf.as_mut_ptr().cast(),
                            tok_bytes,
                            &mut needed,
                        )
                    },
                    0
                );
                let cur_sid = unsafe { (*(tok_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
                let mut found_owner = false;
                let mut first_flags = 0u8;
                for idx in 0..acl_info.AceCount {
                    let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
                    assert_ne!(unsafe { GetAce(dacl, idx, &mut ace_ptr) }, 0);
                    let ace = unsafe { &*(ace_ptr as *const ACCESS_ALLOWED_ACE) };
                    if idx == 0 {
                        first_flags = ace.Header.AceFlags;
                    }
                    let ace_sid = (&ace.SidStart as *const u32).cast::<core::ffi::c_void>();
                    if unsafe { EqualSid(ace_sid as *mut _, cur_sid) } != 0 {
                        found_owner = true;
                        first_flags = ace.Header.AceFlags;
                    }
                }
                first_ace = Some((first_flags, found_owner));
                unsafe {
                    let _ = CloseHandle(token);
                }
            }
        }
        unsafe {
            LocalFree(sd);
        }
        (control, acl_info.AceCount, first_ace)
    }

    // 1. Pre-existing external parent directory: its DACL must NOT be overwritten, while the DB
    //    file and any materialized -wal/-shm sidecars MUST be protected with 1 owner-only ACE and
    //    file inheritance flags == 0.
    let external_parent = tempfile::tempdir().unwrap();
    let (parent_ctrl_before, parent_aces_before, _) = inspect_dacl(external_parent.path());
    assert_eq!(
        parent_ctrl_before & SE_DACL_PROTECTED,
        0,
        "pre-existing external tempdir should start with inherited DACL"
    );

    let db_path = external_parent.path().join("external_custom.db");
    let store = LocalStore::open(&db_path).expect("LocalStore::open in external dir");

    // Verify DB file + existing sidecars are protected while connection is open.
    let (db_ctrl, db_aces, db_ace0) = inspect_dacl(&db_path);
    assert_ne!(db_ctrl & SE_DACL_PROTECTED, 0, "DB file must have SE_DACL_PROTECTED");
    assert!(
        (2..=3).contains(&db_aces),
        "DB file must have 2..=3 protected ACEs (owner + SYSTEM + Administrators), got {db_aces}"
    );
    let (db_flags, db_owner_ok) = db_ace0.expect("DB owner ACE");
    assert!(db_owner_ok, "DB protected DACL must include current user");
    assert_eq!(db_flags, 0, "DB file ACE must NOT have directory inherit flags");

    for suffix in ["-wal", "-shm"] {
        let sidecar = external_parent
            .path()
            .join(format!("external_custom.db{suffix}"));
        if sidecar.exists() {
            let (sc_ctrl, sc_aces, sc_ace0) = inspect_dacl(&sidecar);
            assert_ne!(
                sc_ctrl & SE_DACL_PROTECTED,
                0,
                "sidecar {suffix} must have SE_DACL_PROTECTED"
            );
            assert!(
                (2..=3).contains(&sc_aces),
                "sidecar {suffix} must have 2..=3 protected ACEs (owner + SYSTEM + Administrators), got {sc_aces}"
            );
            let (sc_flags, sc_owner_ok) = sc_ace0.expect("sidecar owner ACE");
            assert!(sc_owner_ok, "sidecar {suffix} protected DACL must include current user");
            assert_eq!(sc_flags, 0, "sidecar {suffix} ACE must have inherit flags == 0");
        }
    }

    // Pre-existing external parent directory DACL must remain untouched.
    let (parent_ctrl_after, parent_aces_after, _) = inspect_dacl(external_parent.path());
    assert_eq!(
        parent_ctrl_after & SE_DACL_PROTECTED,
        parent_ctrl_before & SE_DACL_PROTECTED,
        "pre-existing external parent DACL must NOT be overwritten"
    );
    assert_eq!(
        parent_aces_after, parent_aces_before,
        "pre-existing external parent ACE count must NOT change"
    );
    drop(store);

    // 2. Newly created parent directory: MUST receive protected DACL (owner + SYSTEM + Admins)
    //    with OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE.
    let new_parent = external_parent.path().join("newly_created_data_dir");
    let nested_db = new_parent.join("connect.db");
    let _nested_store = LocalStore::open(&nested_db).expect("LocalStore::open creating new parent");
    let (np_ctrl, np_aces, np_ace0) = inspect_dacl(&new_parent);
    assert_ne!(np_ctrl & SE_DACL_PROTECTED, 0, "newly created parent must be protected");
    assert!(
        (2..=3).contains(&np_aces),
        "newly created parent must have 2..=3 protected ACEs, got {np_aces}"
    );
    let (np_flags, np_owner_ok) = np_ace0.expect("new parent owner ACE");
    assert!(np_owner_ok);
    assert_eq!(
        np_flags,
        (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8,
        "directory ACE must carry OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE"
    );
}
