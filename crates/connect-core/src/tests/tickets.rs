use crate::*;
use super::{read_http_request, write_http_response};

#[test]
fn test_ticket_helpers_duration_priority_and_history_formatting() {
    assert_eq!(format_duration_hhmm(0), "00:00");
    assert_eq!(format_duration_hhmm(43200), "12:00");
    assert_eq!(format_duration_hhmm(5400), "01:30");
    assert_eq!(format_duration_hhmm(-10), "00:00");
    assert_eq!(parse_duration_hhmm("12:00"), Some(43200));
    assert_eq!(parse_duration_hhmm("1:05"), Some(3900));
    assert_eq!(parse_duration_hhmm(""), Some(0));
    assert_eq!(parse_duration_hhmm("12:75"), None);
    assert_eq!(parse_duration_hhmm("bad"), None);

    assert!(status_is_closed("FINISHED"));
    assert!(status_is_closed("CANCELLED"));
    assert!(!status_is_closed("WORK"));
    assert_eq!(priority_label_ru("HIGH"), "Высокий");
    assert_eq!(priority_label_ru("STANDARD"), "Стандартный");
    assert_eq!(priority_label_ru("LOW"), "Низкий");
    assert_eq!(
        subscription_label_ru(true, Some("messages")),
        "Отслеживаю только сообщения"
    );
    assert_eq!(subscription_label_ru(true, Some("full")), "Отслеживаю все");
    assert_eq!(subscription_label_ru(false, Some("none")), "Не отслеживаю");
    assert_eq!(
        parse_ticket_error_body(r#"{"Errors":["Конфликт транзакции","Поле обязательно"]}"#),
        Some("Конфликт транзакции Поле обязательно".to_string())
    );
    assert_eq!(
        parse_ticket_error_body(
            r#"{"error_codes":["SD_SR_RESULT_IS_EMPTY_IN_CLOSED_STATE","UNCLASSIFIED_ERROR"]}"#
        ),
        Some(
            "Для перевода заявки в закрытый статус необходимо заполнить «Отчет о решении»."
                .to_string()
        )
    );
    assert_eq!(
        parse_ticket_error_body(r#"{"error_codes":["SD_SR_VERSION_MISMATCH"]}"#),
        Some(
            "Заявка была изменена другим пользователем. Данные обновлены — проверьте и сохраните повторно."
                .to_string()
        )
    );

    let sys = TicketSystemData {
        statuses: vec![
            TicketStatus {
                id: "st-new".to_string(),
                owner_id: "org-1".to_string(),
                name: "Новая".to_string(),
                status_type: "NEW".to_string(),
                next_statuses: vec!["st-work".to_string()],
                next_statuses_for_receiver: vec![],
                is_deleted: false,
            },
            TicketStatus {
                id: "st-work".to_string(),
                owner_id: "org-1".to_string(),
                name: "Выполняется".to_string(),
                status_type: "WORK".to_string(),
                next_statuses: vec!["st-done".to_string()],
                next_statuses_for_receiver: vec![],
                is_deleted: false,
            },
        ],
        ..Default::default()
    };
    let stage_ev = TicketHistoryItem {
        item_type: "STAGE".to_string(),
        old_value: Some("st-new".to_string()),
        new_value: Some("st-work".to_string()),
        ..Default::default()
    };
    let txt = format_ticket_history_event_ru(&stage_ev, &sys, &|id| format!("Agent:{id}"));
    assert_eq!(txt, "Статус заявки «Новая» изменен на «Выполняется»");

    let exec_ev = TicketHistoryItem {
        item_type: "EXECUTOR".to_string(),
        old_value: None,
        new_value: Some("ag-2".to_string()),
        ..Default::default()
    };
    assert_eq!(
        format_ticket_history_event_ru(&exec_ev, &sys, &|id| format!("Agent:{id}")),
        "Назначен исполнитель: Agent:ag-2"
    );

    // Server can return explicit JSON `null` for Vec/String/bool/int fields.
    let null_payload = r#"{
        "channels": [{"id": "c1", "owner_id": null, "name": "1С-Коннект", "type": null, "is_default": null, "is_deleted": null}],
        "statuses": [{"id": "s1", "owner_id": "o1", "name": "Завершена", "type": "FINISHED", "next_statuses": null, "next_statuses_for_receiver": null, "is_deleted": false}],
        "kinds": [{"id": "k1", "owner_id": "o1", "name": "Услуга", "description": null, "is_deleted": false, "types": null, "lines": null}],
        "types": [{"id": "t1", "owner_id": "o1", "name": "Вид", "additional_fields": null, "is_deleted": false}],
        "unread_tickets": null
    }"#;
    let parsed_sys: TicketDataResponse = serde_json::from_str(null_payload).unwrap();
    assert_eq!(parsed_sys.statuses[0].next_statuses.len(), 0);
    assert_eq!(parsed_sys.kinds[0].types.len(), 0);
    assert_eq!(parsed_sys.types[0].additional_fields.len(), 0);
    assert_eq!(parsed_sys.unread_tickets.len(), 0);
}

#[test]
fn test_ticket_sqlite_persistence_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tickets_cache.db");

    {
        let mut store = LocalStore::open(&db_path).unwrap();
        let session = SessionState {
            router_url: "https://router.test/".to_string(),
            rest_url: "https://rest.test/".to_string(),
            fs_url: "https://fs.test/".to_string(),
            login: "agent@example.com".to_string(),
            password_md5: None,
            agent_id: "ag-1".to_string(),
            user_display_name: "Агент 1".to_string(),
            token: "tok".to_string(),
            remember_me: true,
            session_id: "s-1".to_string(),
            xmpp_url: "wss://xmpp.test/ws".to_string(),
            xmpp_password: "pw".to_string(),
            xmpp_domain: "xmpp.test".to_string(),
            agent_type: 1,
            partner_id: Some("p-1".to_string()),
            organization_id: Some("org-1".to_string()),
            access_to_service_desk: true,
            is_imported: false,
            ..SessionState::default()
        };
        store.save_session(&session).unwrap();

        let sys = TicketSystemData {
            channels: vec![TicketChannel {
                id: "ch-1".to_string(),
                owner_id: "org-1".to_string(),
                name: "1С-Коннект".to_string(),
                channel_type: "CONNECT".to_string(),
                is_default: true,
                is_deleted: false,
            }],
            statuses: vec![TicketStatus {
                id: "st-1".to_string(),
                owner_id: "org-1".to_string(),
                name: "Выполняется".to_string(),
                status_type: "WORK".to_string(),
                next_statuses: vec!["st-2".to_string()],
                next_statuses_for_receiver: vec![],
                is_deleted: false,
            }],
            kinds: vec![TicketKind {
                id: "k-1".to_string(),
                owner_id: "org-1".to_string(),
                name: "Поддержка 1С".to_string(),
                description: None,
                is_deleted: false,
                types: vec!["t-1".to_string()],
                lines: vec!["line-1".to_string()],
            }],
            types: vec![TicketType {
                id: "t-1".to_string(),
                owner_id: "org-1".to_string(),
                name: "Консультация".to_string(),
                additional_fields: vec![],
                is_deleted: false,
            }],
        };
        store.save_ticket_system_data(&sys).unwrap();

        let ticket = TicketSummary {
            id: "tk-1".to_string(),
            owner_id: "org-1".to_string(),
            transaction_id: "tx-1".to_string(),
            support_line_id: "line-1".to_string(),
            number: "1042".to_string(),
            creation_time: "2026-12-26T09:00:00Z".to_string(),
            update_time: Some("2026-12-26T10:00:00Z".to_string()),
            channel_id: "ch-1".to_string(),
            channel_name: "1С-Коннект".to_string(),
            status_id: "st-1".to_string(),
            status_name: "Выполняется".to_string(),
            status_type: "WORK".to_string(),
            kind_id: "k-1".to_string(),
            kind_name: "Поддержка 1С".to_string(),
            type_id: "t-1".to_string(),
            type_name: "Консультация".to_string(),
            initiator_id: "u-client".to_string(),
            initiator_name: "Иван Клиент".to_string(),
            counterpart_id: "cp-1".to_string(),
            counterpart_name: "ООО Ромашка".to_string(),
            executor_id: "ag-1".to_string(),
            executor_name: "Агент 1".to_string(),
            author_id: Some("ag-1".to_string()),
            author_name: Some("Агент 1".to_string()),
            summary: "Обновить конфигурацию".to_string(),
            description: "Нужна помощь с обновлением".to_string(),
            priority: "HIGH".to_string(),
            duration: 3600,
            deadline: Some("2026-12-27T18:00:00+05:00".to_string()),
            result: Some("В процессе".to_string()),
            additional_fields: vec![],
            is_subscribed: true,
            has_important_events: false,
            unread_count: 2,
            last_read_time: None,
            subscription_type: Some("full".to_string()),
        };
        store.upsert_ticket(&ticket).unwrap();
        store
            .replace_ticket_history(
                "tk-1",
                &[TicketHistoryItem {
                    entry_key: "msg-1".to_string(),
                    ticket_id: "tk-1".to_string(),
                    author_id: "u-client".to_string(),
                    author_name: "Иван Клиент".to_string(),
                    item_type: "MESSAGE".to_string(),
                    changed_field: None,
                    change_time: "2026-12-26T09:15:00Z".to_string(),
                    old_value: None,
                    new_value: Some("Добрый день!".to_string()),
                    transaction_id: None,
                    message_id: Some("msg-1".to_string()),
                    is_outgoing: false,
                    is_edited: false,
                    is_deleted: false,
                }],
            )
            .unwrap();
        store
            .replace_ticket_files(
                "tk-1",
                &[TicketFile {
                    id: "tf-1".to_string(),
                    ticket_id: "tk-1".to_string(),
                    author_id: "u-client".to_string(),
                    hash: "abcd".to_string(),
                    name: "error.log".to_string(),
                    size: 512,
                    uploaded_at: "2026-12-26T09:10:00Z".to_string(),
                    preview_url: None,
                    url: "https://fs.test/file/tf-1".to_string(),
                    local_path: Some(r"C:\temp\attachments\error.log".to_string()),
                }],
            )
            .unwrap();
    }

    // Reopen DB and verify everything survived
    let store = LocalStore::open(&db_path).unwrap();
    let sess = store.load_session().unwrap().unwrap();
    assert!(sess.access_to_service_desk);
    let sys = store.load_ticket_system_data(Some("org-1")).unwrap();
    assert_eq!(sys.statuses.len(), 1);
    assert_eq!(sys.statuses[0].next_statuses, vec!["st-2".to_string()]);
    assert_eq!(store.total_unread_tickets().unwrap(), 1);

    let loaded = store.load_ticket("tk-1").unwrap().unwrap();
    assert_eq!(loaded.number, "1042");
    assert_eq!(loaded.result.as_deref(), Some("В процессе"));
    assert_eq!(loaded.duration, 3600);
    let hist = store.load_ticket_history("tk-1").unwrap();
    assert_eq!(hist.len(), 1);
    assert_eq!(hist[0].new_value.as_deref(), Some("Добрый день!"));
    let files = store.load_ticket_files("tk-1").unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].local_path.as_deref(),
        Some(r"C:\temp\attachments\error.log")
    );

    store
        .mark_ticket_read("tk-1", "2026-12-26T10:30:00Z")
        .unwrap();
    assert_eq!(store.total_unread_tickets().unwrap(), 0);
    store
        .update_ticket_shadowing("tk-1", true, Some("messages"))
        .unwrap();
    assert_eq!(
        store.load_ticket("tk-1").unwrap().unwrap().subscription_type.as_deref(),
        Some("messages")
    );
}

#[test]
fn test_ticket_rest_end_to_end_sync_edit_and_file_download() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let patch_calls = Arc::new(AtomicUsize::new(0));
        let patch_calls_srv = Arc::clone(&patch_calls);

        let server = tokio::spawn(async move {
            for _ in 0..20 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 32768];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("");

                let (status_line, content_type, resp_body): (&str, &str, Vec<u8>) =
                    if method == "GET" && path.starts_with("/v1/ticket/data/") {
                        assert!(path.contains("owner_id=org-1"));
                        (
                            "HTTP/1.1 200 OK",
                            "application/json",
                            r#"{
                                "channels":[{"id":"ch-1","owner_id":"org-1","name":"1С-Коннект","type":"CONNECT","is_default":true,"is_deleted":false}],
                                "statuses":[
                                    {"id":"st-work","owner_id":"org-1","name":"Выполняется","type":"WORK","next_statuses":["st-done"],"next_statuses_for_receiver":[],"is_deleted":false},
                                    {"id":"st-done","owner_id":"org-1","name":"Завершена","type":"FINISHED","next_statuses":[],"next_statuses_for_receiver":[],"is_deleted":false}
                                ],
                                "kinds":[{"id":"k-1","owner_id":"org-1","name":"Поддержка","description":null,"is_deleted":false,"types":["t-1"],"lines":["line-1"]}],
                                "types":[{"id":"t-1","owner_id":"org-1","name":"Консультация","additional_fields":[],"is_deleted":false}],
                                "unread_tickets":["tk-100"]
                            }"#.as_bytes().to_vec(),
                        )
                    } else if method == "GET" && path.starts_with("/v1/list/ticket/") {
                        assert!(path.contains("status_ids=st-work"));
                        assert!(path.contains("sort=creation"));
                        (
                            "HTTP/1.1 200 OK",
                            "application/json",
                            r#"[{
                                "id":"tk-100",
                                "owner_id":"org-1",
                                "transaction_id":"tx-1",
                                "line_id":"line-1",
                                "number":"5501",
                                "creation_time":"2026-12-26T08:00:00Z",
                                "update_time":"2026-12-26T09:00:00Z",
                                "channel":{"id":"ch-1","owner_id":"org-1","name":"1С-Коннект","type":"CONNECT"},
                                "status":{"id":"st-work","owner_id":"org-1","name":"Выполняется","type":"WORK"},
                                "kind":{"id":"k-1","owner_id":"org-1","name":"Поддержка"},
                                "type":{"id":"t-1","owner_id":"org-1","name":"Консультация"},
                                "initiator":{"id":"cl-1","name":"Петр","surname":"Петров"},
                                "counterpart_initiator":{"id":"cp-1","short_name":"ООО Альфа"},
                                "executor":{"id":"ag-1","name":"Сергей","surname":"Агентов"},
                                "summary":"Ошибка обмена",
                                "description":"Не выгружаются документы",
                                "priority":"HIGH",
                                "duration":1800,
                                "is_subscribed":true,
                                "unread_count":1,
                                "subscription_type":"full"
                            }]"#.as_bytes().to_vec(),
                        )
                    } else if method == "GET" && path.starts_with("/v1/ticket/executors/") {
                        (
                            "HTTP/1.1 200 OK",
                            "application/json",
                            r#"[{"id":"ag-1","name":"Сергей","surname":"Агентов"},{"id":"ag-2","name":"Анна","surname":"Смирнова"}]"#.as_bytes().to_vec(),
                        )
                    } else if method == "PATCH" && path.starts_with("/v1/ticket/") {
                        patch_calls_srv.fetch_add(1, Ordering::SeqCst);
                        let json_val: serde_json::Value = serde_json::from_str(body_part).unwrap();
                        assert_eq!(json_val["id"], "tk-100");
                        assert_eq!(json_val["transaction_id"], "tx-1");
                        assert_eq!(json_val["status_id"], "st-done");
                        assert!(json_val.get("summary").is_none());
                        (
                            "HTTP/1.1 200 OK",
                            "application/json",
                            br#"{"id":"tk-100","transaction_id":"tx-2"}"#.to_vec(),
                        )
                    } else if method == "GET" && path.starts_with("/v1/ticket/?id=tk-100") {
                        let is_patched = patch_calls_srv.load(Ordering::SeqCst) > 0;
                        let (tx_id, st_id, st_name, st_type) = if is_patched {
                            ("tx-2", "st-done", "Завершена", "FINISHED")
                        } else {
                            ("tx-1", "st-work", "Выполняется", "WORK")
                        };
                        let json = format!(
                            r#"{{
                                "id":"tk-100",
                                "owner_id":"org-1",
                                "transaction_id":"{tx_id}",
                                "line_id":"line-1",
                                "number":"5501",
                                "creation_time":"2026-12-26T08:00:00Z",
                                "update_time":"2026-12-26T09:30:00Z",
                                "channel":{{"id":"ch-1","owner_id":"org-1","name":"1С-Коннект","type":"CONNECT"}},
                                "status":{{"id":"{st_id}","owner_id":"org-1","name":"{st_name}","type":"{st_type}"}},
                                "kind":{{"id":"k-1","owner_id":"org-1","name":"Поддержка"}},
                                "type":{{"id":"t-1","owner_id":"org-1","name":"Консультация"}},
                                "initiator":{{"id":"cl-1","name":"Петр","surname":"Петров"}},
                                "counterpart_initiator":{{"id":"cp-1","short_name":"ООО Альфа"}},
                                "executor":{{"id":"ag-1","name":"Сергей","surname":"Агентов"}},
                                "author":{{"id":"cl-1","name":"Петр","surname":"Петров"}},
                                "summary":"Ошибка обмена",
                                "description":"Не выгружаются документы",
                                "result":"Решено",
                                "priority":"HIGH",
                                "duration":1800,
                                "fields":[],
                                "history":[
                                    {{"author_id":"cl-1","type":"STAGE","change_time":"2026-12-26T08:00:00Z","new_value":"st-work","transaction_id":"tx-1"}},
                                    {{"id":"m-10","author_id":"cl-1","type":"MESSAGE","change_time":"2026-12-26T08:05:00Z","new_value":"Посмотрите пожалуйста"}}
                                ],
                                "files":[
                                    {{"id":"f-99","author_id":"cl-1","hash":"abc","name":"dump.txt","size":11,"uploaded_at":"2026-12-26T08:02:00Z","url":"{base_srv}app/api/v1/download/ticket/f-99"}}
                                ],
                                "is_subscribed":true,
                                "unread_count":1,
                                "subscription_type":"full"
                            }}"#
                        );
                        ("HTTP/1.1 200 OK", "application/json", json.into_bytes())
                    } else if method == "GET" && path == "/app/api/v1/download/ticket/f-99" {
                        (
                            "HTTP/1.1 200 OK",
                            "application/octet-stream",
                            b"hello world".to_vec(),
                        )
                    } else {
                        ("HTTP/1.1 404 Not Found", "text/plain", b"not found".to_vec())
                    };

                let header = format!(
                    "{status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    resp_body.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&resp_body).await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("tickets_e2e.db");
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                fs_url: base.clone(),
                login: "ag@example.com".to_string(),
                password_md5: None,
                agent_id: "ag-1".to_string(),
                user_display_name: "Агентов Сергей".to_string(),
                token: "tok-1".to_string(),
                remember_me: true,
                session_id: "s-1".to_string(),
                xmpp_url: String::new(),
                xmpp_password: String::new(),
                xmpp_domain: "xmpp.test".to_string(),
                agent_type: 1,
                partner_id: Some("p-1".to_string()),
                organization_id: Some("org-1".to_string()),
                access_to_service_desk: true,
                is_imported: false,
                ..SessionState::default()
            },
        );
        let sys = svc.sync_ticket_system_data(None).await.unwrap();
        assert_eq!(sys.statuses.len(), 2);

        let filter = TicketListFilter {
            status_ids: sys.open_status_ids(),
            sort: TicketsSort::Creation,
            limit: Some(50),
            ..Default::default()
        };
        let list = svc.sync_tickets(&filter).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].number, "5501");

        let execs = svc.fetch_ticket_executors(Some("line-1")).await.unwrap();
        assert_eq!(execs.len(), 2);

        let detail = svc.sync_ticket_detail("tk-100").await.unwrap();
        assert_eq!(detail.history.len(), 2);
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.summary.result.as_deref(), Some("Решено"));

        let downloaded = svc
            .download_ticket_file(&detail.files[0], dir.path(), None)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&downloaded).unwrap(), b"hello world");

        let patched = svc
            .edit_ticket(&EditTicketRequest {
                id: "tk-100".to_string(),
                transaction_id: "tx-1".to_string(),
                status_id: Some("st-done".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(patched.summary.transaction_id, "tx-2");
        assert_eq!(patched.summary.status_id, "st-done");
        assert!(patched.summary.is_closed());

        server.abort();
    });
}

#[test]
fn test_ticket_xmpp_encoders_and_incoming_handlers() {
    use crate::xmpp::{
        encode_ticket_replica, encode_ticket_replica_edit, encode_ticket_replica_read,
        encode_ticket_replica_remove, encode_ticket_shadowing, parse_stanza_frame, XmppStanza,
    };

    let xml_rep = encode_ticket_replica(
        "ag-1@xmpp.test",
        "st-1",
        "msg-1",
        "ag-1",
        "tk-1",
        "Ответ & <проверка>",
    );
    assert!(xml_rep.contains(r#"to="ag-1@xmpp.test" type="chat""#));
    assert!(xml_rep.contains(r#"type="replica" subtype="ticket""#));
    assert!(xml_rep.contains("<uid>msg-1</uid>"));
    assert!(xml_rep.contains("<ticket_id>tk-1</ticket_id>"));
    assert!(xml_rep.contains("Ответ &amp; &lt;проверка&gt;"));

    let xml_edit =
        encode_ticket_replica_edit("ag-1@xmpp.test", "st-2", "msg-1", "ag-1", "tk-1", "Новый");
    assert!(xml_edit.contains(r#"type="service-request" subtype="replica_edit""#));
    let xml_rem =
        encode_ticket_replica_remove("ag-1@xmpp.test", "st-3", "msg-1", "ag-1", "tk-1");
    assert!(xml_rem.contains(r#"type="service-request" subtype="replica_remove""#));
    let xml_read = encode_ticket_replica_read(
        "ag-1@xmpp.test",
        "st-4",
        "ag-1",
        "tk-1",
        "2026-12-26T10:00:00+00:00",
    );
    assert!(xml_read.contains(r#"type="read" subtype="service-request""#));
    let xml_sh = encode_ticket_shadowing("ag-1@xmpp.test", "st-5", "ag-1", "tk-1", true, "full");
    assert!(xml_sh.contains(r#"type="shadowing" subtype="service-request""#));
    assert!(xml_sh.contains("<is_enabled>true</is_enabled>"));

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tickets_xmpp.db");
    let svc = super::open_test_service(&db_path);

    let add_xml = r#"<message to="ag-1@xmpp.test" type="chat" id="s1"><buhphone xmlns="jabber:client" type="service-request" subtype="add" timestamp="1766740000000"><uid>u1</uid><service_request_id>tk-5</service_request_id><created_at>2026-12-26T09:00:00Z</created_at><updated_at>2026-12-26T09:00:00Z</updated_at><transaction_id>tx-a</transaction_id><number>777</number><owner_id>org-1</owner_id><support_line_kind_id>line-1</support_line_kind_id><author_id>cl-1</author_id><channel_id>ch-1</channel_id><status_id>st-new</status_id><status_name>Новая</status_name><status_type>NEW</status_type><service_kind_id>k-1</service_kind_id><service_request_type_id>t-1</service_request_type_id><initiator_id>cl-1</initiator_id><initiator_counterpart_id>cp-1</initiator_counterpart_id><executor_id>ag-1</executor_id><summary>Тест XMPP</summary><description>Описание</description><priority>HIGH</priority><duration>600</duration><is_subscribed>true</is_subscribed><unread_count>1</unread_count><subscription_type>full</subscription_type></buhphone></message>"#;
    let stanzas = parse_stanza_frame(add_xml);
    let XmppStanza::Message(parsed_add) = &stanzas[0] else {
        panic!("expected message");
    };
    assert_eq!(
        svc.handle_incoming_ticket_upsert("ag-1", parsed_add).unwrap(),
        Some("tk-5".to_string())
    );
    let loaded = svc.load_cached_ticket_detail("tk-5").unwrap().unwrap();
    assert_eq!(loaded.summary.number, "777");
    assert_eq!(loaded.summary.status_name, "Новая");

    let msg_xml = r#"<message to="ag-1@xmpp.test" type="chat" id="s2"><body>Привет по заявке</body><buhphone xmlns="jabber:client" type="replica" subtype="ticket" timestamp="1766740060000"><uid>tm-1</uid><author_id>cl-1</author_id><ticket_id>tk-5</ticket_id><unread_count>2</unread_count><is_subscribed>true</is_subscribed><has_important_events>true</has_important_events><subscription_type>full</subscription_type></buhphone></message>"#;
    let XmppStanza::Message(parsed_msg) = &parse_stanza_frame(msg_xml)[0] else {
        panic!("expected message");
    };
    svc.handle_incoming_ticket_replica("ag-1", parsed_msg)
        .unwrap();
    let edit_stanza = parse_stanza_frame(&encode_ticket_replica_edit(
        "ag-1@xmpp.test",
        "s3",
        "tm-1",
        "cl-1",
        "tk-5",
        "Исправленный текст",
    ));
    let XmppStanza::Message(parsed_edit) = &edit_stanza[0] else {
        panic!("expected message");
    };
    svc.handle_incoming_ticket_replica_edit(parsed_edit)
        .unwrap();
    let detail = svc.load_cached_ticket_detail("tk-5").unwrap().unwrap();
    assert_eq!(detail.history.len(), 1);
    assert_eq!(detail.history[0].new_value.as_deref(), Some("Исправленный текст"));
    assert!(detail.history[0].is_edited);

    let rem_stanza = parse_stanza_frame(&encode_ticket_replica_remove(
        "ag-1@xmpp.test",
        "s4",
        "tm-1",
        "cl-1",
        "tk-5",
    ));
    let XmppStanza::Message(parsed_rem) = &rem_stanza[0] else {
        panic!("expected message");
    };
    svc.handle_incoming_ticket_replica_remove(parsed_rem)
        .unwrap();
    let detail = svc.load_cached_ticket_detail("tk-5").unwrap().unwrap();
    assert!(detail.history[0].is_deleted);

    let read_stanza = parse_stanza_frame(&encode_ticket_replica_read(
        "ag-1@xmpp.test",
        "s5",
        "ag-1",
        "tk-5",
        "2026-12-26T10:00:00Z",
    ));
    let XmppStanza::Message(parsed_read) = &read_stanza[0] else {
        panic!("expected message");
    };
    svc.handle_incoming_ticket_read(parsed_read).unwrap();
    assert_eq!(svc.total_unread_tickets().unwrap(), 0);
}

#[test]
fn test_sync_my_tickets_query_and_401_reauth() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let seen_urls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_urls_srv = seen_urls.clone();
        let my_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let my_calls_srv = my_calls.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let b_url = base_srv.clone();
                let urls = seen_urls_srv.clone();
                let calls = my_calls_srv.clone();
                tokio::spawn(async move {
                    let (req, _body) = read_http_request(&mut sock).await;
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("POST /v1/connect/") {
                        let body = serde_json::json!({ "rda": b_url, "rest": b_url }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/login/") {
                        let n = calls.load(std::sync::atomic::Ordering::SeqCst);
                        let tok = if n == 0 { "tok-initial" } else { "tok-refreshed" };
                        let body = serde_json::json!({
                            "agent_id": "me-1",
                            "created_at": "2026-12-28T00:00:00Z",
                            "deleted_at": null,
                            "token": tok
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/session/") {
                        let body = serde_json::json!({
                            "session_id": "s-rot",
                            "servers": { "fs": [] },
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-1",
                                    "login": "me@example.com",
                                    "surname": "Иванов",
                                    "name": "Иван",
                                    "counterpart": { "id": "org-1" }
                                }
                            }
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/list/ticket/my/") {
                        let target = first.split_whitespace().nth(1).unwrap_or("").to_string();
                        urls.lock().unwrap().push(target);
                        let call_idx = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if call_idx == 0 {
                            write_http_response(
                                &mut sock,
                                "401 Unauthorized",
                                "application/json",
                                br#"{"error":"token_expired"}"#,
                            )
                            .await;
                        } else {
                            let body = serde_json::json!([
                                {
                                    "id": "tk-my-1",
                                    "owner_id": "org-1",
                                    "line_id": "line-1",
                                    "number": "105",
                                    "summary": "Моя активная заявка",
                                    "status": { "id": "st-work", "name": "В работе", "type": "WORK" },
                                    "executor": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                                    "initiator": { "id": "u-2", "surname": "Петрова", "name": "Анна" },
                                    "creation_time": "2026-12-28T09:00:00Z",
                                    "update_time": "2026-12-28T10:00:00Z"
                                }
                            ])
                            .to_string();
                            write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                        }
                    } else {
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("sync_my_tickets.db");
        let shared_settings = dir.path().join("shared.settings");
        write_encrypted_test_shared_settings(
            &shared_settings,
            &format!(
                "CREATE TABLE authData (userId TEXT, login TEXT, token TEXT, timeDelta INTEGER, rememberMe INTEGER);
                 CREATE TABLE prefsGlobalData (apiUrl TEXT, noipApiUrl TEXT);
                 INSERT INTO authData VALUES ('me-1', 'me@example.com', 'tok-refreshed', 0, 1);
                 INSERT INTO prefsGlobalData VALUES ('{base}', '');"
            ),
            false,
        )
        .unwrap();
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                fs_url: base.clone(),
                login: "me@example.com".to_string(),
                password_md5: None,
                agent_id: "me-1".to_string(),
                user_display_name: "Иванов Иван".to_string(),
                token: "tok-initial".to_string(),
                remember_me: true,
                session_id: "s-1".to_string(),
                organization_id: Some("org-1".to_string()),
                access_to_service_desk: true,
                is_imported: true,
                ..SessionState::default()
            },
        );
        svc.set_original_settings_override(shared_settings, None);

        // 1. Call with iam=None (exact HomeTicketsFragment contract), triggers 401 -> reauth -> retry
        let list = svc
            .sync_my_tickets(None, TicketsSort::Update, Some(i32::MAX))
            .await
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "tk-my-1");
        assert_eq!(list[0].executor_id, "me-1");

        // Persisted in SQLite cache
        let cached = svc.load_cached_tickets().unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].id, "tk-my-1");

        // 2. Call with explicit iam filter
        let list2 = svc
            .sync_my_tickets(Some("executor"), TicketsSort::Creation, Some(25))
            .await
            .unwrap();
        assert_eq!(list2.len(), 1);

        let recorded = seen_urls.lock().unwrap().clone();
        assert_eq!(recorded.len(), 3, "expected 401 + retry + explicit iam call");
        assert_eq!(recorded[0], format!("/v1/list/ticket/my/?sort=update&limit={}", i32::MAX));
        assert_eq!(recorded[1], format!("/v1/list/ticket/my/?sort=update&limit={}", i32::MAX));
        assert_eq!(recorded[2], "/v1/list/ticket/my/?iam=executor&sort=creation&limit=25");

        server.abort();
    });
}

#[test]
fn test_create_ticket_clients_initiators_and_targeted_dictionaries_mock_http() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let seen_put_bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_put_srv = seen_put_bodies.clone();
        let seen_paths = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_paths_srv = seen_paths.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let base_url = base_srv.clone();
                let put_bodies = seen_put_srv.clone();
                let paths = seen_paths_srv.clone();
                tokio::spawn(async move {
                    let (headers, body_bytes) = read_http_request(&mut sock).await;
                    let first = headers.lines().next().unwrap_or("");
                    let target = first.split_whitespace().nth(1).unwrap_or("").to_string();
                    let body_str = String::from_utf8_lossy(&body_bytes).to_string();
                    paths.lock().unwrap().push(format!(
                        "{} {}",
                        first.split_whitespace().next().unwrap_or(""),
                        target
                    ));

                    if first.starts_with("POST /v1/connect/") {
                        let body = serde_json::json!({ "rda": base_url, "rest": base_url }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/login/") {
                        let body = serde_json::json!({
                            "agent_id": "me-1",
                            "created_at": "2026-12-28T00:00:00Z",
                            "token": "tok-c"
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/session/") {
                        let body = serde_json::json!({
                            "session_id": "s-c",
                            "servers": { "rest": base_url, "fs": base_url, "xmpp": "" },
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-1",
                                    "login": "me@example.com",
                                    "name": "Иван",
                                    "surname": "Иванов",
                                    "counterpart": { "id": "org-1" }
                                }
                            }
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("PUT /v1/ticket/") {
                        put_bodies.lock().unwrap().push(body_str.clone());
                        if body_str.contains("bad-line") {
                            let err = r#"{"Errors":["SD_SR_SUPPORTLINE_AND_SERVICEKIND_ARE_NOT_LINKED"]}"#;
                            write_http_response(&mut sock, "400 Bad Request", "application/json", err.as_bytes()).await;
                        } else {
                            let body = serde_json::json!({
                                "id": "tk-new-1",
                                "number": "000123",
                                "transaction_id": "tx-created-1"
                            })
                            .to_string();
                            write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                        }
                    } else if first.starts_with("GET /v1/ticket/?id=tk-new-1") {
                        let body = serde_json::json!({
                            "id": "tk-new-1",
                            "owner_id": "org-1",
                            "transaction_id": "tx-created-1",
                            "line_id": "line-1",
                            "number": "000123",
                            "creation_time": "2026-12-28T12:00:00Z",
                            "update_time": "2026-12-28T12:00:00Z",
                            "channel": { "id": "ch-1", "owner_id": "org-1", "name": "1С-Коннект", "type": "CONNECT", "is_default": true, "is_deleted": false },
                            "status": { "id": "st-new", "owner_id": "org-1", "name": "Новая", "type": "NEW", "next_statuses": ["st-work"], "next_statuses_for_receiver": [], "is_deleted": false },
                            "kind": { "id": "k-1", "owner_id": "org-1", "name": "Поддержка 1С", "is_deleted": false, "types": ["t-1"], "lines": ["line-1"] },
                            "type": { "id": "t-1", "owner_id": "org-1", "name": "Консультация", "is_deleted": false, "additional_fields": [] },
                            "initiator": { "id": "client-u-1", "surname": "Смирнов", "name": "Алексей" },
                            "counterpart_initiator": { "id": "cp-1", "short_name": "ООО Вектор" },
                            "executor": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                            "summary": "Новая заявка",
                            "description": "Описание проблемы",
                            "priority": "STANDARD",
                            "duration": 0,
                            "fields": [{ "id": "FIELD1", "value": "val1" }],
                            "history": [],
                            "files": [],
                            "is_subscribed": true,
                            "unread_count": 0
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/clients/") {
                        let body = serde_json::json!([
                            { "id": "cp-1", "short_name": "ООО Вектор", "brand_name": "Вектор", "region_name": "Москва" }
                        ])
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v2/search/provided/line/users/") {
                        let body = serde_json::json!({
                            "users": [
                                {
                                    "agent": {
                                        "id": "client-cloud-1",
                                        "surname": "Кузнецов",
                                        "name": "Дмитрий",
                                        "counterpart": { "id": "cp-2", "short_name": "ООО Альфа" }
                                    }
                                }
                            ],
                            "total": 1,
                            "is_end": true
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/data/channel/") {
                        let body = serde_json::json!({
                            "id": "ch-9", "owner_id": "org-1", "name": "Телефон", "type": "PHONE", "is_default": false, "is_deleted": false
                        }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/data/kind/") {
                        let body = serde_json::json!({
                            "id": "k-9", "owner_id": "org-1", "name": "ИТС", "is_deleted": false, "types": ["t-9"], "lines": ["line-1"]
                        }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/data/status/") {
                        let body = serde_json::json!({
                            "id": "st-9", "owner_id": "org-1", "name": "Валидация", "type": "VALIDATION", "next_statuses": ["st-done"], "next_statuses_for_receiver": [], "is_deleted": false
                        }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/data/type/") {
                        let body = serde_json::json!({
                            "id": "t-9", "owner_id": "org-1", "name": "Обновление", "is_deleted": false, "additional_fields": []
                        }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("GET /v1/ticket/data/cancel/status/") {
                        let body = serde_json::json!({
                            "id": "st-cancel", "owner_id": "org-1", "name": "Отменена", "type": "CANCELLED", "next_statuses": [], "next_statuses_for_receiver": [], "is_deleted": false
                        }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else {
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("create_ticket.db");
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                fs_url: base.clone(),
                login: "me@example.com".to_string(),
                password_md5: None,
                agent_id: "me-1".to_string(),
                user_display_name: "Иванов Иван".to_string(),
                token: "tok-c".to_string(),
                remember_me: true,
                session_id: "s-c".to_string(),
                xmpp_url: String::new(),
                xmpp_password: String::new(),
                xmpp_domain: "xmpp.test".to_string(),
                agent_type: 1,
                partner_id: Some("org-1".to_string()),
                organization_id: Some("org-1".to_string()),
                access_to_service_desk: true,
                is_imported: false,
                ..SessionState::default()
            },
        );

        // Targeted dictionary sync
        let ch = svc.sync_ticket_channel("ch-9").await.unwrap();
        assert_eq!(ch.name, "Телефон");
        let k = svc.sync_ticket_kind("k-9").await.unwrap();
        assert_eq!(k.types, vec!["t-9".to_string()]);
        let st = svc.sync_ticket_status("st-9", None).await.unwrap();
        assert_eq!(st.status_type, "VALIDATION");
        let ty = svc.sync_ticket_type("t-9").await.unwrap();
        assert_eq!(ty.name, "Обновление");
        let cst = svc.sync_ticket_cancel_status(None).await.unwrap();
        assert_eq!(cst.status_type, "CANCELLED");

        let cached_sys = svc.load_cached_ticket_system_data().unwrap();
        assert!(cached_sys.channel_by_id("ch-9").is_some());
        assert!(cached_sys.kind_by_id("k-9").is_some());
        assert!(cached_sys.status_by_id("st-9").is_some());
        assert!(cached_sys.status_by_id("st-cancel").is_some());
        assert!(cached_sys.type_by_id("t-9").is_some());

        // Clients counterpart search (v1/ticket/clients/)
        let clients = svc.fetch_ticket_clients("Вектор", Some("line-1")).await.unwrap();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].id, "cp-1");
        assert_eq!(clients[0].short_name, "ООО Вектор");

        // Initiator users search (local + cloud v2/search/provided/line/users/)
        let initiators = svc.search_ticket_initiators("line-1", "Куз").await.unwrap();
        assert_eq!(initiators.len(), 1);
        assert_eq!(initiators[0].agent_id, "client-cloud-1");
        assert_eq!(initiators[0].counterpart_name, "ООО Альфа");

        // Create ticket PUT v1/ticket/ with additional_fields
        let req = CreateTicketRequest {
            id: "tk-new-1".to_string(),
            channel_id: "ch-1".to_string(),
            status_id: "st-new".to_string(),
            kind_id: "k-1".to_string(),
            type_id: "t-1".to_string(),
            line_id: "line-1".to_string(),
            initiator_id: "client-u-1".to_string(),
            executor_id: "me-1".to_string(),
            summary: Some("Новая заявка".to_string()),
            duration: 0,
            description: Some("Описание проблемы".to_string()),
            result: None,
            priority: "STANDARD".to_string(),
            deadline: None,
            additional_fields: Some(vec![TicketAdditionalFieldValue {
                id: "FIELD1".to_string(),
                value: "val1".to_string(),
            }]),
        };
        let created = svc.create_ticket(&req).await.unwrap();
        assert_eq!(created.summary.id, "tk-new-1");
        assert_eq!(created.summary.number, "000123");
        assert_eq!(created.summary.transaction_id, "tx-created-1");

        // Verify persisted in SQLite
        let cached = svc.load_cached_ticket_detail("tk-new-1").unwrap().unwrap();
        assert_eq!(cached.summary.number, "000123");
        assert_eq!(cached.summary.additional_fields.len(), 1);

        // Verify PUT JSON payload contained additional_fields
        let put_json = seen_put_bodies.lock().unwrap()[0].clone();
        assert!(put_json.contains(r#""additional_fields""#));
        assert!(put_json.contains(r#""line_id":"line-1""#));

        // Verify server error code is translated to Russian
        let mut bad_req = req.clone();
        bad_req.line_id = "bad-line".to_string();
        let err = svc.create_ticket(&bad_req).await.unwrap_err();
        assert!(
            err.user_message_ru().contains("Услуга"),
            "unexpected error: {}",
            err.user_message_ru()
        );

        server.abort();
    });
}

#[test]
fn test_upload_ticket_file_check_and_multipart_mock_http() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}/");
        let base_srv = base.clone();
        let check_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let check_srv = check_calls.clone();
        let upload_body_seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let upload_srv = upload_body_seen.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let base_url = base_srv.clone();
                let checks = check_srv.clone();
                let upl = upload_srv.clone();
                tokio::spawn(async move {
                    let (headers, body_bytes) = read_http_request(&mut sock).await;
                    let first = headers.lines().next().unwrap_or("");
                    let body_text = String::from_utf8_lossy(&body_bytes).to_string();
                    if first.starts_with("POST /v1/connect/") {
                        let body = serde_json::json!({ "rda": base_url, "rest": base_url }).to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/login/") {
                        let body = serde_json::json!({
                            "agent_id": "me-1",
                            "created_at": "2026-12-28T00:00:00Z",
                            "token": "tok-f"
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /v1/auth/session/") {
                        let body = serde_json::json!({
                            "session_id": "s-f",
                            "servers": { "rest": base_url, "fs": base_url, "xmpp": "" },
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-1",
                                    "login": "me@example.com",
                                    "name": "Иван",
                                    "surname": "Иванов",
                                    "counterpart": { "id": "org-1" }
                                }
                            }
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else if first.starts_with("POST /app/api/v1/check/") {
                        let n = checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        assert!(body_text.contains(r#""file_type":"binary""#));
                        assert!(body_text.contains(r#""type":"line""#));
                        assert!(body_text.contains(r#""request_id":"tk-file-1""#));
                        if n == 0 {
                            write_http_response(&mut sock, "404 Not Found", "application/json", b"{}").await;
                        } else {
                            let body = serde_json::json!({
                                "id": "f-dedup-1",
                                "file": "tr-dedup",
                                "url": "https://fs.test/dedup.txt",
                                "size": 12,
                                "preview_hi_url": "",
                                "preview_hi_sizes": ""
                            })
                            .to_string();
                            write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                        }
                    } else if first.starts_with("POST /app/api/v1/upload/ticket/") {
                        *upl.lock().unwrap() = body_text;
                        let body = serde_json::json!({
                            "id": "f-up-1",
                            "file": "tr-1",
                            "url": "https://fs.test/report.txt",
                            "size": 12,
                            "preview_hi_url": "",
                            "preview_hi_sizes": ""
                        })
                        .to_string();
                        write_http_response(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
                    } else {
                        write_http_response(&mut sock, "200 OK", "application/json", b"{}").await;
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("upload_ticket_file.db");
        let file_path = dir.path().join("report.txt");
        std::fs::write(&file_path, b"hello ticket").unwrap();
        let (svc, _secrets) = super::open_test_service_with_session(
            &db_path,
            &SessionState {
                router_url: base.clone(),
                rest_url: base.clone(),
                fs_url: base.clone(),
                login: "me@example.com".to_string(),
                password_md5: None,
                agent_id: "me-1".to_string(),
                user_display_name: "Иванов Иван".to_string(),
                token: "tok-f".to_string(),
                remember_me: true,
                session_id: "s-f".to_string(),
                xmpp_url: String::new(),
                xmpp_password: String::new(),
                xmpp_domain: "xmpp.test".to_string(),
                agent_type: 1,
                partner_id: Some("org-1".to_string()),
                organization_id: Some("org-1".to_string()),
                access_to_service_desk: true,
                is_imported: false,
                ..SessionState::default()
            },
        );

        let progress_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p_hits = progress_hits.clone();
        let cb: ProgressCallback = std::sync::Arc::new(move |_sent, _total| {
            p_hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });

        // 1. Check returns 404 -> multipart upload happens
        let f1 = svc
            .upload_ticket_file("tk-file-1", &file_path, Some(cb))
            .await
            .unwrap();
        assert_eq!(f1.id, "f-up-1");
        assert_eq!(f1.name, "report.txt");
        assert_eq!(f1.size, 12);
        assert!(progress_hits.load(std::sync::atomic::Ordering::SeqCst) >= 1);

        let raw_multipart = upload_body_seen.lock().unwrap().clone();
        assert!(raw_multipart.contains(r#"name="id""#));
        assert!(raw_multipart.contains(r#"name="md5""#));
        assert!(raw_multipart.contains(r#"name="name""#));
        assert!(raw_multipart.contains(r#"name="request_id""#));
        assert!(raw_multipart.contains(r#"name="data""#));
        assert!(raw_multipart.contains("hello ticket"));

        // 2. Check returns 200 -> dedup shortcut, no second multipart upload
        let f2 = svc
            .upload_ticket_file("tk-file-1", &file_path, None)
            .await
            .unwrap();
        assert_eq!(f2.id, "f-dedup-1");

        // Both persisted in SQLite ticket_files
        let store = LocalStore::open(&db_path).unwrap();
        let files = store.load_ticket_files("tk-file-1").unwrap();
        assert_eq!(files.len(), 2);

        server.abort();
    });
}

#[test]
fn test_xmpp_service_request_file_deleted_and_dictionary_events() {
    // 1. Verify outgoing ServiceRequestFileDeleted XML matches protocol contract
    let xml = crate::xmpp::encode_service_request_file_deleted(
        "me-1@xmpp.test",
        "stanza-del-1",
        "file-42",
        "tk-1",
        "tx-9",
        "me-1",
        "d41d8cd98f00b204e9800998ecf8427e",
        "spec.pdf",
        4096,
        "https://fs.test/spec.pdf",
    );
    assert!(xml.contains(r#"type="service-request-file""#));
    assert!(xml.contains(r#"subtype="deleted""#));
    assert!(xml.contains("<uid>file-42</uid>"));
    assert!(xml.contains("<service_request_id>tk-1</service_request_id>"));
    assert!(xml.contains("<transaction_id>tx-9</transaction_id>"));
    assert!(xml.contains("<author_id>me-1</author_id>"));
    assert!(xml.contains("<hash>d41d8cd98f00b204e9800998ecf8427e</hash>"));
    assert!(xml.contains("<file_name>spec.pdf</file_name>"));
    assert!(xml.contains("<filesize>4096</filesize>"));
    assert!(xml.contains("<file_url>https://fs.test/spec.pdf</file_url>"));

    // 2. Verify incoming ServiceRequestFileDeleted removes file from SQLite
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("xmpp_ticket_dict.db");
    let svc = super::open_test_service(&db_path);
    {
        let store = LocalStore::open(&db_path).unwrap();
        // Verify composite PK (ticket_id, id) allows same file_id in two different tickets
        let base_file = TicketFile {
            id: "shared-file-id".to_string(),
            ticket_id: "tk-a".to_string(),
            author_id: "me-1".to_string(),
            hash: "abc".to_string(),
            name: "shared.pdf".to_string(),
            size: 100,
            uploaded_at: "2026-12-28T10:00:00Z".to_string(),
            preview_url: None,
            url: "https://fs.test/shared.pdf".to_string(),
            local_path: None,
        };
        let mut file_b = base_file.clone();
        file_b.ticket_id = "tk-b".to_string();
        store.upsert_ticket_file(&base_file).unwrap();
        store.upsert_ticket_file(&file_b).unwrap();
        store
            .update_ticket_file_local_path("tk-a", "shared-file-id", "C:\\tmp\\a.pdf")
            .unwrap();
        let files_a = store.load_ticket_files("tk-a").unwrap();
        let files_b = store.load_ticket_files("tk-b").unwrap();
        assert_eq!(files_a.len(), 1);
        assert_eq!(files_a[0].local_path.as_deref(), Some("C:\\tmp\\a.pdf"));
        assert_eq!(files_b.len(), 1);
        assert_eq!(files_b[0].local_path, None);

        store
            .upsert_ticket_file(&TicketFile {
                id: "file-42".to_string(),
                ticket_id: "tk-1".to_string(),
                author_id: "me-1".to_string(),
                hash: "abc".to_string(),
                name: "spec.pdf".to_string(),
                size: 4096,
                uploaded_at: "2026-12-28T10:00:00Z".to_string(),
                preview_url: None,
                url: "https://fs.test/spec.pdf".to_string(),
                local_path: None,
            })
            .unwrap();
    }
    let parsed_del = crate::xmpp::parse_stanza_frame(&xml);
    let crate::xmpp::XmppStanza::Message(del_msg) = &parsed_del[0] else {
        panic!("expected message stanza");
    };
    let tid = svc
        .handle_incoming_ticket_file_event(del_msg, "deleted")
        .unwrap();
    assert_eq!(tid.as_deref(), Some("tk-1"));
    assert!(LocalStore::open(&db_path)
        .unwrap()
        .load_ticket_files("tk-1")
        .unwrap()
        .is_empty());

    // 3. Verify incoming XMPP dictionary events update SQLite directly
    let frames = [
        (
            "service-request-status",
            "add",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-status" subtype="add" timestamp="1700000000000"><uid>u1</uid><service_request_status_id>st-x</service_request_status_id><owner_id>org-1</owner_id><name>Новая X</name><type>NEW</type></buhphone></message>"#,
        ),
        (
            "service-request-status",
            "update",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-status" subtype="update" timestamp="1700000001000"><uid>u2</uid><service_request_status_id>st-x</service_request_status_id><owner_id>org-1</owner_id><name>Новая X2</name><type>NEW</type><next_statuses>st-work</next_statuses><next_statuses>st-cancel</next_statuses></buhphone></message>"#,
        ),
        (
            "service-kind",
            "add",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-kind" subtype="add" timestamp="1700000002000"><uid>u3</uid><service_kind_id>k-x</service_kind_id><owner_id>org-1</owner_id><name>Услуга X</name><description>Desc</description></buhphone></message>"#,
        ),
        (
            "service-request-type",
            "add",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-type" subtype="add" timestamp="1700000003000"><uid>u4</uid><service_request_type_id>t-x</service_request_type_id><owner_id>org-1</owner_id><name>Вид X</name><additional_fields_params><item><field_id>FIELD1</field_id><field_name>Номер договора</field_name><field_hint>Введите номер</field_hint><field_visible>true</field_visible></item></additional_fields_params></buhphone></message>"#,
        ),
        (
            "service-kind-in-support-line-kind",
            "add",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-kind-in-support-line-kind" subtype="add" timestamp="1700000004000"><uid>u5</uid><owner_id>org-1</owner_id><service_kind_id>k-x</service_kind_id><support_line_kind_id>line-77</support_line_kind_id></buhphone></message>"#,
        ),
        (
            "service-request-type-in-service-kind",
            "add",
            r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-type-in-service-kind" subtype="add" timestamp="1700000005000"><uid>u6</uid><owner_id>org-1</owner_id><service_kind_id>k-x</service_kind_id><service_request_type_id>t-x</service_request_type_id></buhphone></message>"#,
        ),
    ];
    for (et, es, raw) in frames {
        let stanzas = crate::xmpp::parse_stanza_frame(raw);
        let crate::xmpp::XmppStanza::Message(m) = &stanzas[0] else {
            panic!("expected message");
        };
        assert!(svc
            .handle_incoming_ticket_dictionary_event(et, es, m)
            .unwrap());
    }

    let sys = LocalStore::open(&db_path)
        .unwrap()
        .load_ticket_system_data(Some("org-1"))
        .unwrap();
    let st = sys.status_by_id("st-x").unwrap();
    assert_eq!(st.name, "Новая X2");
    assert_eq!(st.next_statuses, vec!["st-work".to_string(), "st-cancel".to_string()]);
    let kind = sys.kind_by_id("k-x").unwrap();
    assert_eq!(kind.name, "Услуга X");
    assert_eq!(kind.lines, vec!["line-77".to_string()]);
    assert_eq!(kind.types, vec!["t-x".to_string()]);
    let ty = sys.type_by_id("t-x").unwrap();
    assert_eq!(ty.name, "Вид X");
    assert_eq!(ty.additional_fields.len(), 1);
    assert_eq!(ty.additional_fields[0].id, "FIELD1");
    assert_eq!(ty.additional_fields[0].name, "Номер договора");
    assert_eq!(ty.additional_fields[0].hint, "Введите номер");
    assert!(ty.additional_fields[0].is_visible);

    // Duplicate service-request-status/add must preserve existing next_statuses
    let dup_add_xml = r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-status" subtype="add" timestamp="1700000005200"><uid>u6a</uid><service_request_status_id>st-x</service_request_status_id><owner_id>org-1</owner_id><name>Новая X2</name><type>NEW</type></buhphone></message>"#;
    let crate::xmpp::XmppStanza::Message(m_dup) =
        &crate::xmpp::parse_stanza_frame(dup_add_xml)[0]
    else {
        panic!("expected message");
    };
    assert!(svc
        .handle_incoming_ticket_dictionary_event("service-request-status", "add", m_dup)
        .unwrap());
    let sys_dup = LocalStore::open(&db_path)
        .unwrap()
        .load_ticket_system_data(Some("org-1"))
        .unwrap();
    assert_eq!(
        sys_dup.status_by_id("st-x").unwrap().next_statuses,
        vec!["st-work".to_string(), "st-cancel".to_string()]
    );

    // Clearing next_statuses to [] on status update must overwrite cached transitions
    let clear_st_xml = r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-status" subtype="update" timestamp="1700000005500"><uid>u6b</uid><service_request_status_id>st-x</service_request_status_id><owner_id>org-1</owner_id><name>Новая X3</name><type>NEW</type></buhphone></message>"#;
    let crate::xmpp::XmppStanza::Message(m_clear) =
        &crate::xmpp::parse_stanza_frame(clear_st_xml)[0]
    else {
        panic!("expected message");
    };
    assert!(svc
        .handle_incoming_ticket_dictionary_event("service-request-status", "update", m_clear)
        .unwrap());
    let sys_cleared = LocalStore::open(&db_path)
        .unwrap()
        .load_ticket_system_data(Some("org-1"))
        .unwrap();
    assert!(sys_cleared.status_by_id("st-x").unwrap().next_statuses.is_empty());

    // Delete status & unlink type from kind
    let del_st_xml = r#"<message type="chat"><buhphone xmlns="jabber:client" type="service-request-status" subtype="delete" timestamp="1700000006000"><uid>u7</uid><service_request_status_id>st-x</service_request_status_id></buhphone></message>"#;
    let crate::xmpp::XmppStanza::Message(m_del) = &crate::xmpp::parse_stanza_frame(del_st_xml)[0]
    else {
        panic!("expected message");
    };
    assert!(svc
        .handle_incoming_ticket_dictionary_event("service-request-status", "delete", m_del)
        .unwrap());
    let sys2 = LocalStore::open(&db_path)
        .unwrap()
        .load_ticket_system_data(Some("org-1"))
        .unwrap();
    assert!(sys2.status_by_id("st-x").unwrap().is_deleted);
}
