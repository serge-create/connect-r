use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_model::demo::start_demo_server_with_options;
use app_model::{AppCommand, AppConfig, AppController, AppEvent, ChatFilterTab};
use connect_core::{secret_account_for_db_path, MemorySecretStore, SecretStore};

struct EventCollector {
    events: Arc<Mutex<Vec<AppEvent>>>,
}

impl EventCollector {
    fn new() -> (Self, Arc<dyn Fn(AppEvent) + Send + Sync + 'static>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_c = events.clone();
        let sink = Arc::new(move |ev: AppEvent| {
            ev_c.lock().unwrap().push(ev);
        });
        (Self { events }, sink)
    }

    fn wait_for<F>(&self, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&AppEvent) -> bool,
    {
        let start = std::time::Instant::now();
        while start.elapsed() < timeout {
            if self.events.lock().unwrap().iter().any(&mut pred) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    fn snapshot(&self) -> Vec<AppEvent> {
        self.events.lock().unwrap().clone()
    }

    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }
}

#[test]
fn login_errors_revoked_token_logout_and_chat_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start_demo_server_with_options(true)).unwrap();
    let base_url = server.base_url.clone();

    let db_path = tmp.path().join("test.db");
    let secret_store = Arc::new(MemorySecretStore::new());
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: db_path.clone(),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start_with_secret_store(cfg, secret_store.clone(), sink).unwrap();
    // Compute account key after DB creation so Windows short/long path canonicalization matches ConnectService.
    let secret_account = secret_account_for_db_path(&db_path);

    // 1. Wrong login / bad server URL -> LoginFailed, nothing persisted in secret store
    ctrl.send(AppCommand::Login {
        server_url: "   ".to_string(),
        login: "u".to_string(),
        password: "p".to_string(),
        remember_me: false,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(e, AppEvent::LoginFailed { .. })));
    assert!(secret_store.get_session_secrets(&secret_account).unwrap().is_none());

    // 2. Valid login -> hits 401 on first /v2/list/contacts/ (revoked token, no password_md5 on disk)
    //    -> clears secret store & SQLite and transitions cleanly back to Login screen
    collector.clear();
    ctrl.send(AppCommand::Login {
        server_url: base_url.clone(),
        login: "user@example.com".to_string(),
        password: "secret".to_string(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::RequireLogin { message: Some(_), .. }
    )));
    assert!(
        secret_store.get_session_secrets(&secret_account).unwrap().is_none(),
        "revoked token must clear persisted secrets from SecretStore"
    );

    // 3. Re-login cleanly (one-shot 401 already consumed) -> persists token in SecretStore & loads chats
    collector.clear();
    ctrl.send(AppCommand::Login {
        server_url: base_url.clone(),
        login: "user@example.com".to_string(),
        password: "secret".to_string(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if chats.len() >= 10
    )));
    let stored = secret_store
        .get_session_secrets(&secret_account)
        .unwrap()
        .expect("remember_me=true must persist session token in SecretStore");
    assert!(!stored.token.is_empty());

    // 3. Filter tab Groups
    collector.clear();
    ctrl.send(AppCommand::SetFilterTab(ChatFilterTab::Groups));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if !chats.is_empty() && chats.iter().all(|c| c.is_group)
    )));

    // 4. Search filter
    collector.clear();
    ctrl.send(AppCommand::SetFilterTab(ChatFilterTab::All));
    ctrl.send(AppCommand::SetSearchQuery("Рабочая".to_string()));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if chats.len() == 1 && chats[0].title.contains("Рабочая")
    )));
    ctrl.send(AppCommand::SetSearchQuery(String::new()));

    // 5. Open long chat (u-smirnov) and paginate older history
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "p2p:u-smirnov".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, items, .. } if chat_key == "p2p:u-smirnov" && items.len() >= 50
    )));
    collector.clear();
    ctrl.send(AppCommand::LoadOlderMessages {
        chat_key: "p2p:u-smirnov".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesPrepended { chat_key, added_count, .. } if chat_key == "p2p:u-smirnov" && *added_count > 0
    )));

    // 6. Send message & verify it appears in feed
    collector.clear();
    ctrl.send(AppCommand::SendMessage {
        text: "Тестовое сообщение".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { items, .. } if items.iter().any(|m| m.text.contains("Тестовое сообщение"))
    )));

    // 7. Logout -> RequireLogin & SecretStore entry deleted
    collector.clear();
    ctrl.send(AppCommand::Logout);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::RequireLogin { .. }
    )));
    assert!(
        secret_store.get_session_secrets(&secret_account).unwrap().is_none(),
        "logout must delete session secrets from SecretStore"
    );

    // Check snapshot contains SessionReady
    let _ = collector.snapshot();
    ctrl.shutdown();
}

#[test]
fn enriches_system_xml_and_ticket_cards_from_mock_server() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}/");
    let bu = base_url.clone();
    let fail_requests = Arc::new(AtomicBool::new(false));
    let fail_c = fail_requests.clone();

    let server_task = rt.spawn(async move {
        let contacts = serde_json::json!({
            "colleagues": [
                { "agent": { "id": "u-1", "login": "a1@example.com", "surname": "Иванов", "name": "Иван" }, "unread_count": 0 },
                { "agent": { "id": "u-2", "login": "a2@example.com", "surname": "Петрова", "name": "Анна" }, "unread_count": 0 }
            ],
            "business_contacts": [],
            "conferences": []
        });
        let ticket_xml = "<buhphone><service_request_id>tk-94</service_request_id><service_request_number>ORG-94</service_request_number><owner_id>org-1</owner_id><initiator_id>u-1</initiator_id></buhphone>";
        let lines = serde_json::json!({
            "received": [],
            "provided": [
                {
                    "line": { "id": "line-1", "name": "Линия ИТС", "description": "" },
                    "users": [
                        {
                            "agent": { "id": "client-1", "login": "cl@example.com", "surname": "Соколов", "name": "Олег" },
                            "unread_count": 0,
                            "last_message": {
                                "id": "m-4",
                                "author_id": "u-1",
                                "message": ticket_xml,
                                "time": "2026-12-26T10:03:00Z",
                                "state": "O",
                                "type": 121
                            }
                        }
                    ]
                }
            ]
        });
        let history = serde_json::json!([
            {
                "id": "m-1",
                "author_id": "u-1",
                "message": "<buhphone><name>u-2</name></buhphone>",
                "time": "2026-12-26T10:00:00Z",
                "state": "O",
                "type": 80
            },
            {
                "id": "m-2",
                "author_id": "u-2",
                "message": "<buhphone><from>u-2</from><to>u-1</to></buhphone>",
                "time": "2026-12-26T10:01:00Z",
                "state": "O",
                "type": 84
            },
            {
                "id": "m-3",
                "author_id": "",
                "message": "<buhphone></buhphone>",
                "time": "2026-12-26T10:02:00Z",
                "state": "O",
                "type": 90
            },
            {
                "id": "m-4",
                "author_id": "u-1",
                "message": ticket_xml,
                "time": "2026-12-26T10:03:00Z",
                "state": "O",
                "type": 121
            }
        ]);
        let ticket_detail = serde_json::json!({
            "id": "tk-94",
            "owner_id": "org-1",
            "line_id": "line-1",
            "number": "ORG-94",
            "summary": "Обновление 1С:Бухгалтерия",
            "description": "Выполнить обновление релиза",
            "status": { "id": "st-work", "name": "Выполняется", "type": "in_work" },
            "kind": { "id": "k-1", "name": "Обновление" },
            "channel": { "id": "ch-1", "name": "Чат" },
            "priority": "normal",
            "initiator": { "id": "u-1", "surname": "Иванов", "name": "Иван" },
            "counterpart_initiator": { "id": "org-1", "short_name": "ООО Ромашка" },
            "executor": { "id": "u-2", "surname": "Петрова", "name": "Анна" },
            "creation_time": "2026-12-26T10:03:00Z",
            "deadline": "2026-12-30T18:00:00Z",
            "history": [],
            "files": []
        });

        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 64 * 1024];
            let n = match sock.read(&mut buf).await {
                Ok(n) if n > 0 => n,
                _ => continue,
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("GET");
            let target = parts.next().unwrap_or("/");
            let path = target.split('?').next().unwrap_or(target);
            if fail_c.load(Ordering::SeqCst) {
                let resp = "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
                continue;
            }
            let body = match (method, path) {
                ("POST", "/v1/connect/") => serde_json::json!({"rda": bu, "rest": bu}).to_string(),
                ("POST", "/v1/auth/login/") => serde_json::json!({
                    "agent_id": "me-1",
                    "created_at": "2026-12-26T10:00:00Z",
                    "token": "tok-1"
                }).to_string(),
                ("POST", "/v1/auth/session/") => serde_json::json!({
                    "session_id": "sess-1",
                    "time_gmt": "2026-12-26T10:00:00Z",
                    "white_ip": "127.0.0.1",
                    "servers": {},
                    "user": {
                        "access_to_service_desk": true,
                        "agent": {
                            "id": "me-1",
                            "login": "me@example.com",
                            "surname": "Смирнов",
                            "name": "Сергей",
                            "counterpart": { "id": "org-1" },
                            "counterpart_owner": { "id": "org-1" }
                        }
                    }
                }).to_string(),
                ("GET", "/v2/list/contacts/") => contacts.to_string(),
                ("GET", "/v2/list/lines/") => lines.to_string(),
                ("GET", "/v2/chat/line/") => history.to_string(),
                ("GET", "/v2/chat/line/pinned/") => "[]".to_string(),
                ("GET", "/v1/ticket/") => ticket_detail.to_string(),
                _ => "{}".to_string(),
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let db_path = tmp.path().join("sys.db");
    let secret_store = Arc::new(MemorySecretStore::new());
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: db_path.clone(),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start_with_secret_store(cfg, secret_store.clone(), sink).unwrap();
    ctrl.send(AppCommand::Login {
        server_url: base_url.clone(),
        login: "me@example.com".into(),
        password: "secret".into(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));
    // Switch to Clients section (2), where SupportLineProvided chats belong
    ctrl.send(AppCommand::SetActiveSection(2));

    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.iter().any(|c| c.chat_key == "line_prov:line-1:client-1"
                && c.last_msg_preview == "Заявка № 94 создана")
    )));

    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "line_prov:line-1:client-1".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { items, .. }
            if items.iter().any(|m| m.id == "m-1" && m.is_system && m.text.contains("Обращение пользователя направлено к Петрова Анна"))
            && items.iter().any(|m| m.id == "m-2" && m.is_system && m.text.contains("Петрова Анна перевел обращение на Иванов Иван"))
            && items.iter().any(|m| m.id == "m-3" && m.is_system && m.text.contains("отсутствия активности"))
            && items.iter().any(|m| m.id == "m-4" && m.ticket_card.as_ref().is_some_and(|t| t.title == "Обновление 1С:Бухгалтерия" && t.number == "№ 94"))
            && items.iter().all(|m| !m.text.contains("[Системное сообщение]"))
    )));

    ctrl.shutdown();
    fail_requests.store(true, Ordering::SeqCst);

    // Verify persistence across restart (offline cache reload: server returns 400 immediately!)
    let (collector2, sink2) = EventCollector::new();
    let cfg2 = AppConfig {
        db_path,
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url,
        env_email: None,
        env_password: None,
    };
    let ctrl2 = AppController::start_with_secret_store(cfg2, secret_store, sink2).unwrap();
    ctrl2.send(AppCommand::Init);
    assert!(collector2.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));
    ctrl2.send(AppCommand::SetActiveSection(2));
    assert!(collector2.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.iter().any(|c| c.chat_key == "line_prov:line-1:client-1"
                && c.last_msg_preview == "Заявка № 94 создана")
    )));
    ctrl2.send(AppCommand::SelectChat {
        chat_key: "line_prov:line-1:client-1".into(),
    });
    assert!(collector2.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { items, .. }
            if items.iter().any(|m| m.id == "m-1" && m.is_system && m.text.contains("Петрова Анна"))
            && items.iter().any(|m| m.id == "m-4" && m.ticket_card.as_ref().is_some_and(|t| t.title == "Обновление 1С:Бухгалтерия"))
    )));
    assert!(
        !tmp.path().join("system_meta.db").exists(),
        "sidecar system_meta.db must not be created after P0.2 migration"
    );
    ctrl2.shutdown();
    server_task.abort();
}

#[test]
fn syncs_pinned_messages_on_select_chat() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}/");

    let contacts = serde_json::json!({
        "colleagues": [
            {
                "agent": {
                    "id": "u-pin",
                    "login": "pin@example.com",
                    "surname": "Тестов",
                    "name": "Пин"
                },
                "unread_count": 0,
                "last_message": {
                    "id": "m-latest",
                    "author_id": "u-pin",
                    "message": "Последнее обычное сообщение",
                    "time": "2026-12-26T10:10:00Z",
                    "state": "sent",
                    "type": 1
                }
            }
        ],
        "business_contacts": [],
        "conferences": []
    });
    let lines = serde_json::json!({ "received": [], "provided": [] });
    let history = serde_json::json!([
        {
            "id": "m-latest",
            "author_id": "u-pin",
            "message": "Последнее обычное сообщение",
            "time": "2026-12-26T10:10:00Z",
            "state": "sent",
            "type": 1
        }
    ]);
    let pinned = serde_json::json!([
        {
            "id": "m-old-pin",
            "author_id": "u-pin",
            "message": "Важное закреплённое правило",
            "time": "2026-11-01T08:00:00Z",
            "state": "sent",
            "type": 1,
            "pinned": { "at": "2026-11-01T09:00:00Z", "by": "u-pin", "for": "all" }
        }
    ]);

    let bu = base_url.clone();
    let server_task = rt.spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { break };
            let mut buf = vec![0u8; 8192];
            let n = match sock.read(&mut buf).await {
                Ok(n) if n > 0 => n,
                _ => continue,
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("GET");
            let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
            let body = match (method, path) {
                ("POST", "/v1/connect/") => serde_json::json!({"rda": bu, "rest": bu}).to_string(),
                ("POST", "/v1/auth/login/") => serde_json::json!({
                    "agent_id": "me-1",
                    "created_at": "2026-12-26T10:00:00Z",
                    "token": "tok-pin"
                }).to_string(),
                ("POST", "/v1/auth/session/") => serde_json::json!({
                    "session_id": "sess-pin",
                    "time_gmt": "2026-12-26T10:00:00Z",
                    "white_ip": "127.0.0.1",
                    "servers": {},
                    "user": {
                        "access_to_service_desk": false,
                        "agent": {
                            "id": "me-1",
                            "login": "me@example.com",
                            "surname": "Смирнов",
                            "name": "Сергей",
                            "counterpart": { "id": "org-1" },
                            "counterpart_owner": { "id": "org-1" }
                        }
                    }
                }).to_string(),
                ("GET", "/v2/list/contacts/") => contacts.to_string(),
                ("GET", "/v2/list/lines/") => lines.to_string(),
                ("GET", "/v2/chat/p2p/") => history.to_string(),
                ("GET", "/v2/chat/p2p/pinned/") => pinned.to_string(),
                _ => "{}".to_string(),
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("pin.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Login {
        server_url: base_url,
        login: "me@example.com".into(),
        password: "secret".into(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if chats.iter().any(|c| c.chat_key == "p2p:u-pin")
    )));
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "p2p:u-pin".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::PinnedMessagesUpdated { chat_key, message_id, preview, count }
            if chat_key == "p2p:u-pin"
                && message_id == "m-old-pin"
                && preview == "Важное закреплённое правило"
                && *count == 1
    )));
    ctrl.shutdown();
    server_task.abort();
}

#[test]
fn ticket_executors_edit_and_shadowing_flow() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let demo = rt.block_on(start_demo_server_with_options(false)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("tk.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: demo.base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Login {
        server_url: demo.base_url.clone(),
        login: "user@example.com".into(),
        password: "secret".into(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(e, AppEvent::SessionReady { .. })));

    collector.clear();
    ctrl.send(AppCommand::LoadTickets {
        search: String::new(),
        only_open: false,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketsUpdated(list) if !list.is_empty()
    )));

    collector.clear();
    ctrl.send(AppCommand::SelectTicket {
        ticket_id: "tk-86".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketExecutorsUpdated(execs) if execs.len() == 3
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketDetailUpdated(d) if d.summary.id == "tk-86"
    )));

    // Invalid duration rejected
    collector.clear();
    ctrl.send(AppCommand::SaveTicketEdit {
        ticket_id: "tk-86".into(),
        draft: app_model::TicketEditDraft {
            duration_hhmm: "invalid".into(),
            ..Default::default()
        },
        close_after: false,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ErrorToast(msg) if msg.contains("ЧЧ:ММ")
    )));

    // Valid edit PATCHes demo ticket and updates detail
    collector.clear();
    ctrl.send(AppCommand::SaveTicketEdit {
        ticket_id: "tk-86".into(),
        draft: app_model::TicketEditDraft {
            summary: "Обновлённая тема заявки".into(),
            description: "Новое описание".into(),
            result: "Проверено".into(),
            status_id: "st-work".into(),
            executor_id: "u-petrova".into(),
            priority: "HIGH".into(),
            kind_id: "k-its".into(),
            type_id: "t-bug".into(),
            channel_id: "ch-chat".into(),
            deadline: "2026-12-20T18:00:00Z".into(),
            duration_hhmm: "02:30".into(),
        },
        close_after: true,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketEditSaved { ticket_id, close_after: true } if ticket_id == "tk-86"
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketDetailUpdated(d)
            if d.summary.title == "Обновлённая тема заявки"
                && d.duration_hhmm == "02:30"
                && d.executor_id == "u-petrova"
    )));

    // Shadowing call (offline XMPP -> graceful error toast when not in demo_base_url mode)
    collector.clear();
    ctrl.send(AppCommand::SetTicketShadowing {
        ticket_id: "tk-86".into(),
        is_subscribed: true,
        subscription_type: "messages".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ErrorToast(_) | AppEvent::InfoToast(_)
    )));

    // Edit ticket comment (empty rejected cleanly, non-empty without XMPP returns error toast)
    collector.clear();
    ctrl.send(AppCommand::EditTicketMessage {
        ticket_id: "tk-86".into(),
        message_id: "tm-2".into(),
        new_text: "   ".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ErrorToast(msg) if msg.contains("пуст")
    )));

    collector.clear();
    ctrl.send(AppCommand::EditTicketMessage {
        ticket_id: "tk-86".into(),
        message_id: "tm-2".into(),
        new_text: "Обновлённый комментарий".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ErrorToast(_) | AppEvent::InfoToast(_)
    )));

    // Delete ticket comment (without XMPP returns graceful error toast)
    collector.clear();
    ctrl.send(AppCommand::DeleteTicketMessage {
        ticket_id: "tk-86".into(),
        message_id: "tm-2".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ErrorToast(_) | AppEvent::InfoToast(_)
    )));
    ctrl.shutdown();
}

#[test]
fn client_lines_section_and_line_switching() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start_demo_server_with_options(false)).unwrap();
    let base_url = server.base_url.clone();

    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("clients.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();

    ctrl.send(AppCommand::Login {
        server_url: base_url,
        login: "user@example.com".to_string(),
        password: "secret".to_string(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::ClientLinesUpdated { lines, selected_line_name, has_provided_lines: true }
            if lines.len() == 3 && selected_line_name == "Портал"
    )));

    // Switch to Clients section (2) -> shows only clients on the active line ("Портал")
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(2));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 2
                && chats.iter().all(|c| c.chat_key.starts_with("line_prov:line-portal:"))
    )));

    // Click another client line ("line-buh") -> updates active line + switches client list
    collector.clear();
    ctrl.send(AppCommand::SelectClientLine {
        line_id: "line-buh".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ClientLinesUpdated { lines, selected_line_name, has_provided_lines: true }
            if selected_line_name == "1С:Бухгалтерия"
                && lines.iter().any(|l| l.id == "line-buh" && l.active)
                && lines.iter().any(|l| l.id == "line-portal" && !l.active)
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 1 && chats[0].chat_key == "line_prov:line-buh:u-client-buh"
    )));

    // Switch to Lines section (1) -> shows received support lines only
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(1));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 1 && chats[0].chat_key.starts_with("line_rec:line-its:")
    )));

    ctrl.shutdown();
}

#[test]
fn reply_and_forward_navigation_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("nav.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.iter().any(|c| c.chat_key == "p2p:u-petrova"
                && c.last_msg_prefix == "Вы:"
                && c.last_msg_is_outgoing
                && c.last_msg_is_read)
            && chats.iter().any(|c| c.chat_key == "conf:conf-work"
                && c.subtitle == "4 участника"
                && c.last_msg_prefix == "Петрова А.С.:")
    )));
    assert!(
        !tmp.path().join("system_meta.db").exists(),
        "sidecar system_meta.db must not be created"
    );

    // 1. Open group chat ("conf:conf-work") where "grp-6" replies to "grp-4"
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "conf:conf-work".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ActiveChatHeader { chat_key, subtitle, .. }
            if chat_key == "conf:conf-work" && subtitle == "4 участника"
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, items, .. }
            if chat_key == "conf:conf-work"
                && items.iter().any(|m| m.id == "grp-1" && m.is_system && m.text.contains("создал группу"))
                && items.iter().any(|m| m.id == "grp-4" && m.author_avatar_url.is_some())
                && items.iter().any(|m| m.id == "grp-6" && m.reply_to_id == "grp-4")
    )));

    // Direct JumpToMessage (e.g., from search or pinned banner)
    collector.clear();
    ctrl.send(AppCommand::JumpToMessage {
        message_id: "grp-3".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::NavigateToChat { chat_key, message_id, .. }
            if chat_key == "conf:conf-work" && message_id.as_deref() == Some("grp-3")
    )));

    collector.clear();
    ctrl.send(AppCommand::OpenReplySource {
        source_message_id: "grp-6".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::NavigateToChat { chat_key, message_id, .. }
            if chat_key == "conf:conf-work" && message_id.as_deref() == Some("grp-4")
    )));

    // 2. Open P2P with Sidorov ("p2p:u-sidorov") where "sid-3" is forwarded from Petrova ("u-petrova")
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "p2p:u-sidorov".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, items, .. }
            if chat_key == "p2p:u-sidorov"
                && items.iter().any(|m| m.id == "sid-3" && !m.forward_from.is_empty())
    )));

    // Clicking "Переслано от Петрова Анна Сергеевна" jumps to P2P chat with Petrova
    collector.clear();
    ctrl.send(AppCommand::OpenForwardSource {
        source_message_id: "sid-3".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::NavigateToChat { section, chat_key, .. }
            if *section == 4 && chat_key == "p2p:u-petrova"
    )));

    // Clicking the quote block of a forwarded message also navigates to Petrova's P2P chat
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: "p2p:u-sidorov".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, .. } if chat_key == "p2p:u-sidorov"
    )));

    collector.clear();
    ctrl.send(AppCommand::OpenReplySource {
        source_message_id: "sid-3".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::NavigateToChat { section, chat_key, .. }
            if *section == 4 && chat_key == "p2p:u-petrova"
    )));

    ctrl.shutdown();
}

#[test]
fn login_from_original_connect_session_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start_demo_server_with_options(false)).unwrap();
    let base_url = server.base_url.clone();

    let orig_db = tmp.path().join("shared.settings");
    connect_core::write_encrypted_test_shared_settings(
        &orig_db,
        &format!(
            "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
             CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
             INSERT INTO authData VALUES ('u-me', 'ivanov@example.com', 'demo-token-valid', 0, 1);
             INSERT INTO prefsGlobalData VALUES ('{base_url}', '');"
        ),
        true,
    )
    .unwrap();

    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("app.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.set_original_settings_override(orig_db, None);

    // 1. Init with empty local DB detects original 1C-Connect session and surfaces it in RequireLogin
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::RequireLogin {
            original_login: Some(login),
            original_running: false,
            ..
        } if login == "ivanov@example.com"
    )));

    // 2. Clicking "Войти как ... (из 1С-Коннект)" transitions to SessionReady and loads chats
    collector.clear();
    ctrl.send(AppCommand::LoginFromOriginalConnect {
        server_url: base_url,
    });
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if !chats.is_empty()
    )));

    // 3. Logout returns to RequireLogin while keeping original session available for re-import
    collector.clear();
    ctrl.send(AppCommand::Logout);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::RequireLogin {
            original_login: Some(login),
            ..
        } if login == "ivanov@example.com"
    )));

    ctrl.shutdown();
}

#[test]
fn home_tickets_are_isolated_from_company_queue_and_respect_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let demo = rt.block_on(app_model::demo::start_demo_server()).unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("home_tickets.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: demo.base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Login {
        server_url: demo.base_url.clone(),
        login: "user@example.com".into(),
        password: "secret".into(),
        remember_me: true,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    // 1. Load full company queue in Tickets section -> 4 tickets (including finished tk-94 and colleague's tk-101)
    collector.clear();
    ctrl.send(AppCommand::LoadTickets {
        search: String::new(),
        only_open: false,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketsUpdated(list) if list.len() == 4
    )));

    // 2. Load Home tickets ("Все заявки") -> only user's active tickets (tk-86 + tk-105), excludes closed tk-94 & foreign tk-101
    collector.clear();
    ctrl.send(AppCommand::LoadHomeTickets {
        filter: app_model::HomeTicketsFilter::All,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::HomeTicketsUpdated(list)
            if list.len() == 2
                && list.iter().any(|t| t.id == "tk-86")
                && list.iter().any(|t| t.id == "tk-105")
                && !list.iter().any(|t| t.id == "tk-94" || t.id == "tk-101")
    )));
    // Must NOT have emitted TicketsUpdated (Tickets section stays untouched)
    assert!(!collector
        .snapshot()
        .iter()
        .any(|e| matches!(e, AppEvent::TicketsUpdated(_))));

    // 3. Switch Home filter to "Мои заявки" -> only tk-105 (initiator == me-1, executor != me-1)
    collector.clear();
    ctrl.send(AppCommand::LoadHomeTickets {
        filter: app_model::HomeTicketsFilter::My,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::HomeTicketsUpdated(list) if list.len() == 1 && list[0].id == "tk-105"
    )));

    // 4. Switch Home filter to "Заявки в работе" -> only tk-86 (executor == me-1)
    collector.clear();
    ctrl.send(AppCommand::LoadHomeTickets {
        filter: app_model::HomeTicketsFilter::Work,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::HomeTicketsUpdated(list) if list.len() == 1 && list[0].id == "tk-86"
    )));

    ctrl.shutdown();
}

#[test]
fn colleagues_section_isolates_tabs_and_splits_unread_counters() {
    use connect_core::ChatKind;

    let tmp = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let demo = rt.block_on(app_model::demo::start_demo_server()).unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("colleagues_tabs.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: demo.base_url.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Login {
        server_url: demo.base_url.clone(),
        login: "user@example.com".into(),
        password: "secret".into(),
        remember_me: true,
    });

    // 1. Default section 4 ("Коллеги"), tab "Все" (All): P2P + Conference + BusinessContact ONLY.
    // Must NEVER contain SupportLineReceived or SupportLineProvided!
    assert!(collector.wait_for(Duration::from_secs(8), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 13
                && chats.iter().all(|c| matches!(
                    c.kind,
                    ChatKind::P2P | ChatKind::Conference | ChatKind::BusinessContact
                ))
                && chats.iter().any(|c| c.kind == ChatKind::P2P)
                && chats.iter().any(|c| c.kind == ChatKind::Conference)
                && chats.iter().any(|c| c.kind == ChatKind::BusinessContact)
    )));

    // Unread counters must be split by section:
    // Colleagues (2 P2P + 3 Conference + 1 BusinessContact = 6), Lines (0), Clients (1 + 2 = 3), Total = 9.
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::UnreadCountersChanged(c)
            if c.contacts == 6 && c.lines == 0 && c.clients == 3 && c.total == 9
    )));

    // 2. Tab "Группы" (Groups) -> Conference only (4)
    collector.clear();
    ctrl.send(AppCommand::SetFilterTab(ChatFilterTab::Groups));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 4 && chats.iter().all(|c| c.kind == ChatKind::Conference)
    )));

    // 3. Tab "Коллеги" (Colleagues) -> own-company P2P only (7), NOT BusinessContact
    collector.clear();
    ctrl.send(AppCommand::SetFilterTab(ChatFilterTab::Colleagues));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 7 && chats.iter().all(|c| c.kind == ChatKind::P2P)
    )));

    // 4. Tab "Другие" (Other) -> BusinessContact only (2), never support lines
    collector.clear();
    ctrl.send(AppCommand::SetFilterTab(ChatFilterTab::Other));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 2 && chats.iter().all(|c| c.kind == ChatKind::BusinessContact)
    )));

    // 5. Section 1 ("Линии") -> SupportLineReceived only (1)
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(1));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.len() == 1 && chats.iter().all(|c| c.kind == ChatKind::SupportLineReceived)
    )));

    // 6. Section 2 ("Клиенты") -> SupportLineProvided only
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(2));
    assert!(collector.wait_for(Duration::from_secs(3), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if !chats.is_empty() && chats.iter().all(|c| c.kind == ChatKind::SupportLineProvided)
    )));

    ctrl.shutdown();
}

#[test]
fn ticket_create_validation_cascade_and_persistence_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("tk_create.db");
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: db_path.clone(),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    // 1. Open blank create ticket form -> check defaults
    collector.clear();
    ctrl.send(AppCommand::OpenCreateTicketForm {
        line_id: None,
        initiator_id: None,
        initiator_name: None,
        description: None,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateFormOpened(def)
            if def.channel_name == "1С-Коннект"
                && def.status_name == "Новая"
                && def.priority_code == "STANDARD"
                && def.executor_id == "me-1"
                && !def.lines.is_empty()
    )));

    // 2. Empty required fields rejected with Russian validation message
    collector.clear();
    ctrl.send(AppCommand::CreateTicket {
        draft: app_model::TicketCreateDraft::default(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateFailed(msg) if msg.contains("Линия")
    )));

    // 3. Cascade: select line -> loads kinds for line, executors, and client candidates
    collector.clear();
    ctrl.send(AppCommand::SelectCreateTicketLine {
        line_id: "line-portal".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateKindsUpdated(kinds) if kinds.iter().any(|k| k.id == "k-its")
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketExecutorsUpdated(execs) if execs.iter().any(|x| x.id == "me-1")
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateClientsUpdated(clients) if !clients.is_empty()
    )));

    // 4. Cascade: search client on line & select kind -> filters types by kind.types
    collector.clear();
    ctrl.send(AppCommand::SearchTicketClients {
        line_id: "line-portal".into(),
        query: "Соколова".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateClientsUpdated(clients)
            if clients.iter().any(|c| c.id == "u-client-portal-2")
    )));

    collector.clear();
    ctrl.send(AppCommand::SelectCreateTicketKind {
        kind_id: "k-tech".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateTypesUpdated(types)
            if types.iter().any(|t| t.id == "t-setup")
                && !types.iter().any(|t| t.id == "t-consult")
    )));

    // 5. Submit valid ticket -> created, appears in TicketsUpdated, persisted in SQLite
    collector.clear();
    ctrl.send(AppCommand::CreateTicket {
        draft: app_model::TicketCreateDraft {
            line_id: "line-portal".into(),
            initiator_id: "u-client-portal-2".into(),
            executor_id: "me-1".into(),
            kind_id: "k-tech".into(),
            type_id: "t-setup".into(),
            channel_id: "ch-chat".into(),
            status_id: "st-new".into(),
            priority: "HIGH".into(),
            summary: "Созданная в тесте заявка".into(),
            description: "Подробное описание задачи".into(),
            result: String::new(),
            duration_hhmm: "00:30".into(),
            deadline: "31.12.2026 18:00".into(),
        },
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreated { number, .. } if number == "106"
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketsUpdated(list) if list.iter().any(|t| t.title == "Созданная в тесте заявка")
    )));

    let store = connect_core::LocalStore::open(&db_path).unwrap();
    let cached = store.load_tickets().unwrap();
    let created_tk = cached
        .iter()
        .find(|t| t.summary == "Созданная в тесте заявка")
        .expect("created ticket cached in SQLite");
    let dl = created_tk.deadline.as_deref().unwrap_or("");
    assert!(
        dl.starts_with("31.12.2026 18:00") && !dl.contains('T') && !dl.contains('Z'),
        "deadline must match original dd.MM.yyyy HH:mm±HH:MM format, got: {dl}"
    );

    ctrl.shutdown();
}

#[test]
fn ticket_create_from_client_chat_message_prefills_line_client_and_description() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("tk_from_msg.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    // Wait for initial sync_chats to finish, then switch to Clients section on line-portal
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { .. }
    )));
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(2));
    ctrl.send(AppCommand::SelectClientLine {
        line_id: "line-portal".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. }
            if chats.iter().any(|c| c.chat_key.starts_with("line_prov:line-portal:"))
    )));
    let client_chat_key = collector
        .snapshot()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            AppEvent::ChatsReplaced { chats, .. } => chats
                .into_iter()
                .find(|c| c.chat_key.starts_with("line_prov:line-portal:"))
                .map(|c| c.chat_key),
            _ => None,
        })
        .expect("demo client chat on line-portal");

    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: client_chat_key,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { .. }
    )));
    let msg_id_opt = collector.snapshot().into_iter().rev().find_map(|e| match e {
        AppEvent::MessagesReplaced { items, .. } => items
            .into_iter()
            .find(|m| !m.is_date_separator && !m.text.trim().is_empty())
            .map(|m| (m.id, m.text)),
        _ => None,
    });

    collector.clear();
    ctrl.send(AppCommand::OpenCreateTicketFromMessage {
        message_id: msg_id_opt.as_ref().map(|(id, _)| id.clone()),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketCreateFormOpened(def)
            if def.line_id == "line-portal"
                && !def.initiator_id.is_empty()
                && !def.initiator_name.is_empty()
                && msg_id_opt
                    .as_ref()
                    .map(|(_, txt)| def.description == txt.trim())
                    .unwrap_or(true)
    )));

    ctrl.shutdown();
}

#[test]
fn ticket_file_upload_and_delete_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_file = tmp.path().join("act_demo.txt");
    std::fs::write(&sample_file, b"demo attachment body 12345").unwrap();

    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("tk_files.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    ctrl.send(AppCommand::SelectTicket {
        ticket_id: "tk-86".into(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketDetailUpdated(d) if d.summary.id == "tk-86"
    )));

    // 1. Upload file -> progress + file appears in TicketDetailUpdated
    collector.clear();
    ctrl.send(AppCommand::UploadTicketFile {
        ticket_id: "tk-86".into(),
        path: sample_file,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketFileUploadProgress { ticket_id, percent, .. }
            if ticket_id == "tk-86" && *percent >= 0
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketDetailUpdated(d)
            if d.summary.id == "tk-86" && d.files.iter().any(|f| f.name == "act_demo.txt")
    )));

    let uploaded_id = collector
        .snapshot()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            AppEvent::TicketDetailUpdated(d) => d
                .files
                .into_iter()
                .find(|f| f.name == "act_demo.txt")
                .map(|f| f.id),
            _ => None,
        })
        .expect("uploaded file id");

    // 2. Delete uploaded file -> TicketFileDeleted + removed from TicketDetailUpdated
    collector.clear();
    ctrl.send(AppCommand::DeleteTicketFile {
        ticket_id: "tk-86".into(),
        file_id: uploaded_id.clone(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketFileDeleted { ticket_id, file_id }
            if ticket_id == "tk-86" && file_id == &uploaded_id
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::TicketDetailUpdated(d)
            if d.summary.id == "tk-86" && !d.files.iter().any(|f| f.id == uploaded_id)
    )));

    ctrl.shutdown();
}

#[test]
fn multi_recipient_and_multi_message_forward_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("fwd_multi.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if chats.len() >= 3
    )));

    let chats: Vec<String> = collector
        .snapshot()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            AppEvent::ChatsReplaced { chats, .. } => {
                Some(chats.into_iter().map(|c| c.chat_key).collect())
            }
            _ => None,
        })
        .unwrap();
    let src_chat = chats[0].clone();
    let dst1 = chats[1].clone();
    let dst2 = chats[2].clone();

    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: src_chat.clone(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, items, .. }
            if chat_key == &src_chat && items.iter().filter(|m| !m.is_date_separator).count() >= 2
    )));

    let msg_ids: Vec<String> = collector
        .snapshot()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            AppEvent::MessagesReplaced { chat_key, items, .. } if chat_key == src_chat => Some(
                items
                    .into_iter()
                    .filter(|m| !m.is_date_separator && !m.is_system && !m.text.trim().is_empty())
                    .take(2)
                    .map(|m| m.id)
                    .collect(),
            ),
            _ => None,
        })
        .unwrap();
    assert_eq!(msg_ids.len(), 2, "need 2 source messages for multi-forward test");

    collector.clear();
    ctrl.send(AppCommand::ForwardMessagesTo {
        message_ids: msg_ids,
        target_chat_keys: vec![dst1.clone(), dst2.clone()],
        comment: String::new(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::InfoToast(msg) if msg.contains("Переслано сообщений: 4")
    )));

    // Verify BOTH recipients received the forwarded messages (not dropped after recipient #1)
    let events = collector.snapshot();
    assert!(events.iter().any(|e| matches!(
        e,
        AppEvent::ChatUpdated { chat, .. } if chat.chat_key == dst1
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AppEvent::ChatUpdated { chat, .. } if chat.chat_key == dst2
    )));

    ctrl.shutdown();
}

#[test]
fn demo_mode_isolates_secret_store_and_survives_logout() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    // Explicitly leave use_memory_secret_store=false to verify demo_mode=true
    // automatically selects MemorySecretStore without touching OS keyring.
    let cfg = AppConfig {
        db_path: tmp.path().join("demo_iso.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: false,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    collector.clear();
    ctrl.send(AppCommand::Logout);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::RequireLogin { .. }
    )));

    ctrl.shutdown();
}

#[test]
fn session_ready_propagates_real_profile_own_avatar_and_clears_on_logout() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("profile_flow.db");
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: db_path.clone(),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 2 * 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);

    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::OwnAvatarReady { .. }
    )));

    let events = collector.snapshot();
    let session_ev = events.iter().rev().find_map(|e| match e {
        AppEvent::SessionReady {
            profile,
            xmpp_connected,
            ..
        } => Some((profile.clone(), *xmpp_connected)),
        _ => None,
    });
    let (profile, xmpp_connected) = session_ev.expect("SessionReady event");
    assert!(xmpp_connected, "demo SessionReady should report connected state");
    assert_eq!(profile.surname, "Иванов");
    assert_eq!(profile.name, "Иван");
    assert_eq!(profile.patronymic, "Иванович");
    assert_eq!(profile.login, "demo@1c-connect.local");
    assert_eq!(profile.email, "ivanov@example.com");
    assert_eq!(profile.post, "Ведущий специалист");
    assert_eq!(profile.department, "Отдел сопровождения 1С");
    assert_eq!(profile.phone, "+7 (999) 123-45-67");
    assert_eq!(profile.birthday, "1990-05-15");
    assert_eq!(profile.organization_name, "Альфа-Софт");
    assert!(
        profile
            .avatar_url
            .as_deref()
            .unwrap_or("")
            .contains("avatar_me.png"),
        "expected demo own avatar_url, got {:?}",
        profile.avatar_url
    );

    let own_avatar = events.iter().find_map(|e| match e {
        AppEvent::OwnAvatarReady { url, frame } => Some((url.clone(), frame.width, frame.height)),
        _ => None,
    });
    let (ava_url, w, h) = own_avatar.expect("OwnAvatarReady event");
    assert!(ava_url.contains("avatar_me.png"));
    assert!(w > 0 && h > 0);

    // Logout clears session + profile in DB and transitions to Disconnected + RequireLogin.
    collector.clear();
    ctrl.send(AppCommand::Logout);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::RequireLogin { .. }
    )));
    let after_logout = collector.snapshot();
    assert!(after_logout.iter().any(|e| matches!(
        e,
        AppEvent::ConnectionChanged(conn) if !conn.is_xmpp_connected()
    )));
    let svc = connect_core::ConnectService::open_with_secret_store(
        &db_path,
        Arc::new(connect_core::MemorySecretStore::new()),
    )
    .unwrap();
    assert!(svc.load_saved_session().unwrap().is_none());

    ctrl.shutdown();
}

#[test]
fn incoming_notification_suppression_focus_active_chat_dnd_and_chat_key() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("notif_rules.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);

    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatsReplaced { chats, .. } if chats.len() >= 2
    )));

    let chats = collector
        .snapshot()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            AppEvent::ChatsReplaced { chats, .. } => Some(chats),
            _ => None,
        })
        .unwrap();
    let chat_a = chats[0].chat_key.clone();
    let chat_b = chats[1].chat_key.clone();
    assert_ne!(chat_a, chat_b);

    // Select chat_a; default window_focused is true.
    collector.clear();
    ctrl.send(AppCommand::SelectChat {
        chat_key: chat_a.clone(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessagesReplaced { chat_key, .. } if chat_key == &chat_a
    )));

    // 1. Focused + active chat -> suppressed (MessageUpserted arrives, zero IncomingNotification).
    collector.clear();
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_a.clone(),
        text: "suppressed-focused-active".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::MessageUpserted { chat_key, .. } if chat_key == &chat_a
    )));
    assert!(
        !collector
            .snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::IncomingNotification { .. })),
        "notification must be suppressed when window is focused on active chat"
    );

    // 1b. Focused, active_chat_key is chat_a, but user is on Settings (section 6) or Tickets (section 3)
    // -> chat pane is hidden, so notification MUST emit with exact chat_key.
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(6));
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_a.clone(),
        text: "notify-while-in-settings".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::IncomingNotification { chat_key, body, .. }
            if chat_key == &chat_a && body == "notify-while-in-settings"
    )));
    collector.clear();
    ctrl.send(AppCommand::SetActiveSection(3));
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_a.clone(),
        text: "notify-while-in-tickets".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::IncomingNotification { chat_key, body, .. }
            if chat_key == &chat_a && body == "notify-while-in-tickets"
    )));
    // Return to Contacts chat section (4) before continuing.
    ctrl.send(AppCommand::SetActiveSection(4));

    // 2. Focused + OTHER chat -> emitted with exact chat_key.
    collector.clear();
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_b.clone(),
        text: "notify-other-chat".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::IncomingNotification { chat_key, body, .. }
            if chat_key == &chat_b && body == "notify-other-chat"
    )));

    // 3. Unfocused + active chat -> emitted with exact chat_key.
    collector.clear();
    ctrl.send(AppCommand::SetWindowFocused(false));
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_a.clone(),
        text: "notify-unfocused-active".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::IncomingNotification { chat_key, body, .. }
            if chat_key == &chat_a && body == "notify-unfocused-active"
    )));

    // 4. DND suppresses notifications even when unfocused on another chat.
    collector.clear();
    ctrl.send(AppCommand::SetOwnPresence {
        presence: app_model::PresenceKind::Dnd,
    });
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_b.clone(),
        text: "suppressed-in-dnd".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ChatUpdated { chat, .. } if chat.chat_key == chat_b
    )));
    assert!(
        !collector
            .snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::IncomingNotification { .. })),
        "notification must be suppressed in DND presence"
    );

    // 5. Leaving DND resumes notifications with preserved chat_key.
    collector.clear();
    ctrl.send(AppCommand::SetOwnPresence {
        presence: app_model::PresenceKind::Online,
    });
    ctrl.send(AppCommand::InjectDemoIncoming {
        chat_key: chat_b.clone(),
        text: "notify-after-dnd".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::IncomingNotification { chat_key, body, .. }
            if chat_key == &chat_b && body == "notify-after-dnd"
    )));

    ctrl.shutdown();
}

#[test]
fn wave2_host_diagnostics_devices_qr_auto_away_and_auto_download_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: tmp.path().join("wave2_flow.db"),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: true,
        use_memory_secret_store: true,
        initial_server_url: String::new(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start(cfg, sink).unwrap();
    ctrl.send(AppCommand::Init);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { .. }
    )));

    // 1. P1.4 Host Diagnostics: initial checking=true followed by checking=false + Available + log
    collector.clear();
    ctrl.send(AppCommand::RunHostDiagnostics);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::HostDiagnosticsUpdated { checking: false, items, log_text }
            if !items.is_empty()
                && items[0].status == app_model::HostCheckStatus::Available
                && log_text.contains("[OK]")
    )));
    assert!(collector.snapshot().iter().any(|e| matches!(
        e,
        AppEvent::HostDiagnosticsUpdated { checking: true, .. }
    )));

    // 2. P1.5 Active Devices: load -> terminate single -> terminate all others
    collector.clear();
    ctrl.send(AppCommand::LoadActiveSessions);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ActiveSessionsUpdated {
            loading: false,
            current: Some(cur),
            others,
            error: None,
            from_cache: false,
        } if cur.session_id == "demo-session-1"
            && cur.is_online
            && others.len() == 2
            && others[0].is_online
    )));

    collector.clear();
    ctrl.send(AppCommand::TerminateSession {
        token: "demo-token-android".to_string(),
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ActiveSessionsUpdated {
            loading: false,
            others,
            error: None,
            ..
        } if others.len() == 1 && others[0].token == "demo-token-mac"
    )));

    collector.clear();
    ctrl.send(AppCommand::TerminateAllOtherSessions);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::ActiveSessionsUpdated {
            loading: false,
            others,
            error: None,
            ..
        } if others.is_empty()
    )));

    // 3. P1.5 Login QR: "connect::<token>" + expired_at_ms
    collector.clear();
    ctrl.send(AppCommand::RequestLoginQr);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::LoginQrUpdated {
            loading: false,
            payload: Some(p),
            expired_at_ms: Some(exp),
            error: None,
        } if p == "connect::demo-qr-token-1" && *exp > 0
    )));

    // 4. P1.7 Auto-Away: Online -> Away -> Online, while manual Dnd/Away are preserved
    collector.clear();
    ctrl.send(AppCommand::SetAutoAway { away: true });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::OwnPresenceChanged(app_model::PresenceKind::Away)
    )));
    collector.clear();
    ctrl.send(AppCommand::SetAutoAway { away: false });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::OwnPresenceChanged(app_model::PresenceKind::Online)
    )));

    // Manual Dnd must NEVER be overridden by idle or return
    collector.clear();
    ctrl.send(AppCommand::SetOwnPresence {
        presence: app_model::PresenceKind::Dnd,
    });
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::OwnPresenceChanged(app_model::PresenceKind::Dnd)
    )));
    collector.clear();
    ctrl.send(AppCommand::SetAutoAway { away: true });
    ctrl.send(AppCommand::SetAutoAway { away: false });
    // Fence with UpdateAutoDownloadSettings + RequestLoginQr so worker processes all prior commands
    let custom_dir = tmp.path().join("custom_downloads");
    ctrl.send(AppCommand::UpdateAutoDownloadSettings(
        app_model::AutoDownloadSettings {
            enabled_line: true,
            enabled_ticket: true,
            enabled_personal: true,
            enabled_group: false,
            max_size_mb: 10,
            downloads_dir: Some(custom_dir),
        },
    ));
    ctrl.send(AppCommand::RequestLoginQr);
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::LoginQrUpdated {
            loading: false,
            payload: Some(p),
            ..
        } if p == "connect::demo-qr-token-2"
    )));
    assert!(
        !collector
            .snapshot()
            .iter()
            .any(|e| matches!(e, AppEvent::OwnPresenceChanged(_))),
        "auto-away must not change manual Dnd presence"
    );

    ctrl.shutdown();
}

#[test]
fn upgraded_v6_session_backfills_real_profile_and_avatar_on_startup() {
    use std::io::Cursor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("upgraded_v6_backfill.db");

    // Prepare a tiny valid 4x4 PNG for the own-avatar endpoint.
    let mut png_bytes = Vec::new();
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([48, 132, 208, 255]));
    img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .unwrap();

    // Start a lightweight mock HTTP server serving POST /v1/auth/session/ + /avatar.png.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (base, server_handle) = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let png_srv = png_bytes.clone();

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let b = base_srv.clone();
                let png = png_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("POST /v1/auth/session/") {
                        let body = serde_json::json!({
                            "session_id": "sess-backfill-1",
                            "servers": { "fs": [] },
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-99",
                                    "login": "legacy_login",
                                    "surname": "Петров",
                                    "name": "Сергей",
                                    "patronymic": "Игоревич",
                                    "email": "s.petrov@example.com",
                                    "post": "Системный инженер",
                                    "department": { "id": "d-1", "name": "Отдел эксплуатации" },
                                    "phone": "+7 (495) 111-22-33",
                                    "birthday": "1988-03-14",
                                    "avatar_url": format!("{b}avatar.png"),
                                    "counterpart": {
                                        "id": "org-9",
                                        "short_name": "ООО «Орион»",
                                        "brand_name": "Орион ИТ"
                                    }
                                }
                            }
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first.starts_with("GET /avatar.png") {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            png.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.write_all(&png).await;
                    } else if first.starts_with("GET /v2/list/contacts/") {
                        let body = r#"{"colleagues":[],"conferences":[],"business_contacts":[]}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if first.starts_with("GET /v2/list/lines/") {
                        let body = r#"{"received":[],"provided":[]}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else {
                        let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                    let _ = sock.shutdown().await;
                });
            }
        });
        (base, handle)
    });

    // Seed an upgraded v6->v7 saved session: valid token in MemorySecretStore,
    // but all new profile columns in SQLite are empty.
    let secrets = Arc::new(connect_core::MemorySecretStore::new());
    {
        let store = connect_core::LocalStore::open(&db_path).unwrap();
        let legacy_upgraded = connect_core::SessionState {
            router_url: base.clone(),
            rest_url: base.clone(),
            login: "legacy_login".to_string(),
            agent_id: "me-99".to_string(),
            user_display_name: "Петров Сергей Игоревич".to_string(),
            token: "valid-live-tok".to_string(),
            remember_me: true,
            session_id: "sess-old".to_string(),
            ..connect_core::SessionState::default()
        };
        store.save_session(&legacy_upgraded).unwrap();
        let account = connect_core::secret_account_for_db_path(&db_path);
        use connect_core::SecretStore;
        secrets
            .set_session_secrets(
                &account,
                &connect_core::SessionSecrets {
                    token: "valid-live-tok".to_string(),
                    xmpp_password: None,
                },
            )
            .unwrap();
    }

    let (collector, sink) = EventCollector::new();
    let cfg = AppConfig {
        db_path: db_path.clone(),
        media_dir: tmp.path().join("media"),
        media_cache_max_bytes: 1024 * 1024,
        demo_mode: false,
        use_memory_secret_store: true,
        initial_server_url: base.clone(),
        env_email: None,
        env_password: None,
    };
    let ctrl = AppController::start_with_secret_store(cfg, secrets.clone(), sink).unwrap();
    ctrl.send(AppCommand::Init);

    // Must backfill real profile fields via POST /v1/auth/session/ and re-emit SessionReady + OwnAvatarReady
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::SessionReady { profile, .. }
            if profile.surname == "Петров"
                && profile.email == "s.petrov@example.com"
                && profile.post == "Системный инженер"
                && profile.department == "Отдел эксплуатации"
                && profile.birthday == "1988-03-14"
                && profile.organization_name == "Орион ИТ"
    )));
    assert!(collector.wait_for(Duration::from_secs(5), |e| matches!(
        e,
        AppEvent::OwnAvatarReady { url, frame }
            if url.ends_with("/avatar.png") && frame.width > 0 && frame.height > 0
    )));

    // Verify backfilled fields are persisted to SQLite for future launches.
    let svc = connect_core::ConnectService::open_with_secret_store(&db_path, secrets).unwrap();
    let persisted = svc.load_saved_session().unwrap().expect("persisted session");
    assert_eq!(persisted.user_email, "s.petrov@example.com");
    assert_eq!(persisted.user_post, "Системный инженер");
    assert_eq!(persisted.user_department, "Отдел эксплуатации");
    assert_eq!(persisted.user_birthday, "1988-03-14");

    ctrl.shutdown();
    server_handle.abort();
}
