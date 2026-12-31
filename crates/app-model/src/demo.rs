use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{Datelike, Duration, Local, TimeZone, Utc};
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

pub const DEMO_AUTH_TOKEN: &str = "demo-token-valid";
pub const MAX_DEMO_BODY_BYTES: usize = 16 * 1024 * 1024;
const DEMO_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

enum HttpReadError {
    PayloadTooLarge,
    BadRequest,
    ClosedOrTimeout,
}

fn is_public_demo_route(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        ("POST", "/v1/connect/") | ("POST", "/v1/auth/login/")
    )
}

fn has_valid_demo_bearer(headers_str: &str) -> bool {
    let expected = format!("Bearer {DEMO_AUTH_TOKEN}");
    headers_str.lines().skip(1).any(|line| {
        line.split_once(':')
            .map(|(k, v)| k.trim().eq_ignore_ascii_case("authorization") && v.trim() == expected)
            .unwrap_or(false)
    })
}

/// Handle keeping the local in-process mock server alive.
pub struct DemoServer {
    pub base_url: String,
    shutdown: Arc<AtomicBool>,
    pub contacts_calls: Arc<AtomicUsize>,
    pub force_first_401: Arc<AtomicBool>,
    pub last_lines_period: Arc<AtomicU32>,
}

impl Drop for DemoServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

pub async fn start_demo_server() -> std::io::Result<DemoServer> {
    start_demo_server_with_options(false).await
}

pub async fn start_demo_server_with_options(force_first_401: bool) -> std::io::Result<DemoServer> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let port = addr.port();
    let base_url = format!("http://{addr}/");
    let shutdown = Arc::new(AtomicBool::new(false));
    let contacts_calls = Arc::new(AtomicUsize::new(0));
    let first_401 = Arc::new(AtomicBool::new(force_first_401));
    let last_lines_period = Arc::new(AtomicU32::new(0));

    let data = Arc::new(std::sync::Mutex::new(DemoData::build(&base_url)));
    let sd = shutdown.clone();
    let cc = contacts_calls.clone();
    let f401 = first_401.clone();
    let llp = last_lines_period.clone();
    let bu = base_url.clone();

    tokio::spawn(async move {
        loop {
            if sd.load(Ordering::SeqCst) {
                break;
            }
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let d = data.clone();
            let cc = cc.clone();
            let f401 = f401.clone();
            let llp = llp.clone();
            let bu = bu.clone();

            tokio::spawn(async move {
                let (headers_str, body_bytes) = match read_full_http_request(&mut sock).await {
                    Ok(req) => req,
                    Err(HttpReadError::PayloadTooLarge) => {
                        let body = r#"{"error":"payload_too_large"}"#;
                        let resp = format!(
                            "HTTP/1.1 413 Payload Too Large\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.shutdown().await;
                        return;
                    }
                    Err(HttpReadError::BadRequest) => {
                        let body = r#"{"error":"bad_request"}"#;
                        let resp = format!(
                            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.shutdown().await;
                        return;
                    }
                    Err(HttpReadError::ClosedOrTimeout) => return,
                };
                let first_line = headers_str.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let target = parts.next().unwrap_or("/");
                let parsed_url = Url::parse(&format!("http://localhost{target}")).ok();
                let path = parsed_url.as_ref().map(|u| u.path()).unwrap_or(target);
                let body_part_owned = String::from_utf8_lossy(&body_bytes).to_string();
                let body_part = body_part_owned.as_str();

                if !is_public_demo_route(method, path) && !has_valid_demo_bearer(&headers_str) {
                    let body = r#"{"error":"unauthorized"}"#;
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                    return;
                }

                if path.starts_with("/demo-media/") {
                    let (content_type, bytes) = {
                        let guard = d.lock().unwrap();
                        let (ct, slice) = guard.media_for(path);
                        (ct, slice.to_vec())
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(&bytes).await;
                    let _ = sock.shutdown().await;
                    return;
                }

                if method == "GET" && path.starts_with("/app/api/v1/download/ticket/") {
                    let fid = path.trim_start_matches("/app/api/v1/download/ticket/");
                    let bytes = {
                        let guard = d.lock().unwrap();
                        guard
                            .uploaded_ticket_files
                            .get(fid)
                            .cloned()
                            .unwrap_or_else(|| {
                                format!("Demo ticket file content for {fid}\n").into_bytes()
                            })
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(&bytes).await;
                    let _ = sock.shutdown().await;
                    return;
                }

                let (status, json_body) = {
                    let mut d = d.lock().unwrap();
                    match (method, path) {
                    ("POST", "/v1/connect/") => (
                        "200 OK",
                        json!({"rda": bu, "rest": bu}).to_string(),
                    ),
                    ("POST", "/v1/auth/login/") => {
                        if body_part.contains("badpass") {
                            ("403 Forbidden", r#"{"error":"wrong_password"}"#.to_string())
                        } else if body_part.contains("limit405") {
                            ("405 Method Not Allowed", r#"{"error":"session_limit"}"#.to_string())
                        } else {
                            (
                                "200 OK",
                                json!({
                                    "agent_id": "me-1",
                                    "created_at": "2026-12-26T10:00:00Z",
                                    "deleted_at": null,
                                    "token": "demo-token-valid"
                                })
                                .to_string(),
                            )
                        }
                    }
                    ("POST", "/v1/auth/session/") => (
                        "200 OK",
                        json!({
                            "session_id": "demo-session-1",
                            "time_gmt": "2026-12-26T10:00:00Z",
                            "white_ip": "127.0.0.1",
                            "servers": {"fs": [{"host": format!("127.0.0.1:{port}"), "protocol": "http", "secure": false}]},
                            "user": {
                                "access_to_service_desk": true,
                                "agent": {
                                    "id": "me-1",
                                    "login": "user@example.com",
                                    "surname": "Иванов",
                                    "name": "Иван",
                                    "patronymic": "Иванович",
                                    "email": "ivanov@example.com",
                                    "post": "Ведущий специалист",
                                    "department": { "id": "dept-1", "name": "Отдел сопровождения 1С" },
                                    "phone": "+7 (999) 123-45-67",
                                    "birthday": "1990-05-15",
                                    "avatar_url": format!("{bu}demo-media/avatar_me.png"),
                                    "avatar_small_url": format!("{bu}demo-media/avatar_me.png"),
                                    "counterpart": {
                                        "id": "org-1",
                                        "short_name": "ООО «Альфа-Софт»",
                                        "brand_name": "Альфа-Софт",
                                        "region_name": "Москва"
                                    },
                                    "counterpart_owner": { "id": "org-1" }
                                }
                            }
                        })
                        .to_string(),
                    ),
                    ("POST", "/v1/auth/logout/") => ("200 OK", "{}".to_string()),
                    ("GET", "/v1/auth/login/") => (
                        "200 OK",
                        serde_json::to_string(&d.active_sessions)
                            .unwrap_or_else(|_| "[]".to_string()),
                    ),
                    ("DELETE", "/v1/auth/login/") => {
                        let target_tok = serde_json::from_str::<Value>(body_part)
                            .ok()
                            .and_then(|v| v.get("token").and_then(Value::as_str).map(str::to_string));
                        if let Some(tok) = target_tok {
                            d.active_sessions.retain(|s| {
                                s.get("token").and_then(Value::as_str) != Some(tok.as_str())
                            });
                        } else {
                            d.active_sessions.retain(|s| {
                                s.get("session_id").and_then(Value::as_str)
                                    == Some("demo-session-1")
                            });
                        }
                        ("200 OK", "{}".to_string())
                    }
                    ("GET", "/v1/auth/login/token/") => {
                        d.qr_counter += 1;
                        let exp = (Utc::now() + Duration::minutes(5)).to_rfc3339();
                        let body = json!({
                            "token": format!("demo-qr-token-{}", d.qr_counter),
                            "expired_at": exp
                        })
                        .to_string();
                        ("200 OK", body)
                    }
                    ("GET", "/v2/list/contacts/") => {
                        let call_idx = cc.fetch_add(1, Ordering::SeqCst);
                        if call_idx == 0 && f401.swap(false, Ordering::SeqCst) {
                            ("401 Unauthorized", r#"{"error":"expired"}"#.to_string())
                        } else {
                            ("200 OK", d.contacts.to_string())
                        }
                    }
                    ("GET", "/v2/list/lines/") => {
                        if let Some(period) = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "period"))
                            .and_then(|(_, v)| v.parse::<u32>().ok())
                        {
                            llp.store(period, Ordering::SeqCst);
                        }
                        ("200 OK", d.lines.to_string())
                    }
                    ("PATCH", "/v2/conference/") => {
                        let conf_id = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        let enabled = if body_part.contains("is_notifications_enabled") {
                            !body_part.contains("\r\n\r\nfalse")
                                && !body_part.contains("\n\nfalse")
                                && !body_part.contains("\"false\"")
                        } else {
                            true
                        };
                        let mut updated = json!({
                            "id": conf_id,
                            "notifications_enabled": enabled
                        });
                        if let Some(confs) = d
                            .contacts
                            .get_mut("conferences")
                            .and_then(Value::as_array_mut)
                        {
                            if let Some(c) = confs.iter_mut().find(|c| {
                                c.get("id").and_then(Value::as_str) == Some(conf_id.as_str())
                            }) {
                                c["notifications_enabled"] = json!(enabled);
                                updated = c.clone();
                            }
                        }
                        ("200 OK", updated.to_string())
                    }
                    ("GET", "/v2/chat/p2p/") | ("GET", "/v2/chat/conference/") | ("GET", "/v2/chat/line/") => {
                        let id = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "id" || k == "line_id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        let date_start = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "date_start"))
                            .map(|(_, v)| v.to_string());
                        let limit = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "limit"))
                            .and_then(|(_, v)| v.parse::<usize>().ok())
                            .unwrap_or(50);
                        let msgs = d.query_messages(&id, date_start.as_deref(), limit);
                        ("200 OK", serde_json::to_string(&msgs).unwrap_or_else(|_| "[]".to_string()))
                    }
                    ("GET", "/v2/chat/p2p/pinned/")
                    | ("GET", "/v2/chat/conference/pinned/")
                    | ("GET", "/v2/chat/line/pinned/") => {
                        let id = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "id" || k == "line_id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        let pinned = d.query_pinned(&id);
                        ("200 OK", serde_json::to_string(&pinned).unwrap_or_else(|_| "[]".to_string()))
                    }
                    ("PUT", "/v1/chat/p2p/send/text/")
                    | ("PUT", "/v1/chat/conference/send/text/")
                    | ("PUT", "/v1/chat/line/send/text/")
                    | ("PATCH", "/v1/chat/p2p/read/")
                    | ("PATCH", "/v1/chat/conference/read/")
                    | ("PATCH", "/v1/chat/line/read/")
                    | ("POST", "/files.php") => ("200 OK", "{}".to_string()),
                    ("GET", "/v1/ticket/data/") => ("200 OK", d.ticket_data.to_string()),
                    ("GET", "/v1/list/ticket/") | ("GET", "/v1/list/ticket/line/") => {
                        ("200 OK", d.tickets.to_string())
                    }
                    ("GET", "/v1/list/ticket/my/") => {
                        let my_list: Vec<Value> = d
                            .tickets
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|t| {
                                let exec_id = t
                                    .pointer("/executor/id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let init_id = t
                                    .pointer("/initiator/id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let sub = t
                                    .get("is_subscribed")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                exec_id == "me-1" || init_id == "me-1" || sub
                            })
                            .cloned()
                            .collect();
                        (
                            "200 OK",
                            serde_json::to_string(&my_list).unwrap_or_else(|_| "[]".to_string()),
                        )
                    }
                    ("GET", "/v1/ticket/executors/") => (
                        "200 OK",
                        json!([
                            { "id": "me-1", "surname": "Иванов", "name": "Иван", "patronymic": "Иванович" },
                            { "id": "u-petrova", "surname": "Петрова", "name": "Анна", "patronymic": "Сергеевна" },
                            { "id": "u-sidorov", "surname": "Сидоров", "name": "Алексей", "patronymic": "Викторович" }
                        ])
                        .to_string(),
                    ),
                    ("GET", "/v1/ticket/clients/") => {
                        let q = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "q"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        ("200 OK", d.search_ticket_clients(&q).to_string())
                    }
                    ("POST", "/v2/search/provided/line/users/") => {
                        ("200 OK", d.search_line_users(body_part).to_string())
                    }
                    ("PUT", "/v1/ticket/") => {
                        let resp = d.create_ticket(body_part);
                        ("200 OK", resp.to_string())
                    }
                    ("PATCH", "/v1/ticket/") => {
                        let tx = d.apply_ticket_patch(body_part);
                        ("200 OK", json!({ "id": "ok", "transaction_id": tx }).to_string())
                    }
                    ("GET", "/v1/ticket/") => {
                        let tid = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        ("200 OK", d.ticket_detail(&tid).to_string())
                    }
                    ("POST", "/app/api/v1/check/") => ("404 Not Found", "{}".to_string()),
                    ("POST", "/app/api/v1/upload/ticket/") => {
                        let resp = d.upload_ticket_file(&bu, &body_bytes);
                        ("200 OK", resp.to_string())
                    }
                    ("DELETE", "/v1/demo/ticket/file/") => {
                        let tid = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "ticket_id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        let fid = parsed_url
                            .as_ref()
                            .and_then(|u| u.query_pairs().find(|(k, _)| k == "file_id"))
                            .map(|(_, v)| v.to_string())
                            .unwrap_or_default();
                        d.delete_ticket_file(&tid, &fid);
                        ("200 OK", "{}".to_string())
                    }
                    _ => ("200 OK", "{}".to_string()),
                }
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
                    json_body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    Ok(DemoServer {
        base_url,
        shutdown,
        contacts_calls,
        force_first_401: first_401,
        last_lines_period,
    })
}

struct DemoData {
    contacts: Value,
    lines: Value,
    messages_by_id: std::collections::HashMap<String, Vec<Value>>,
    ticket_data: Value,
    tickets: Value,
    ticket_details: std::collections::HashMap<String, Value>,
    uploaded_ticket_files: std::collections::HashMap<String, Vec<u8>>,
    next_ticket_num: u32,
    active_sessions: Vec<Value>,
    qr_counter: u32,
    img_shot_a: Vec<u8>,
    img_shot_b: Vec<u8>,
    img_chart: Vec<u8>,
    avatar_me: Vec<u8>,
    avatar_petrova: Vec<u8>,
    avatar_sidorov: Vec<u8>,
    avatar_smirnov: Vec<u8>,
    audio_wav: Vec<u8>,
}

impl DemoData {
    fn build(base_url: &str) -> Self {
        let mut messages_by_id: std::collections::HashMap<String, Vec<Value>> =
            std::collections::HashMap::new();

        let img_a_url = format!("{base_url}demo-media/shot_a.png");
        let img_b_url = format!("{base_url}demo-media/shot_b.png");
        let img_chart_url = format!("{base_url}demo-media/chart.png");
        let ava_petrova_url = format!("{base_url}demo-media/avatar_petrova.png");
        let ava_sidorov_url = format!("{base_url}demo-media/avatar_sidorov.png");
        let ava_smirnov_url = format!("{base_url}demo-media/avatar_smirnov.png");

        // Rich P2P chat matching chat_p2p__rich reference (grouped bursts, files, email, edited)
        messages_by_id.insert(
            "u-petrova".to_string(),
            vec![
                json!({
                    "id": "pet-1",
                    "author_id": "u-petrova",
                    "message": "+7 (900) 000-00-00 Коллега из филиала, не стартуют автоматически службы кассы, проверь на всех рабочих местах до конца дня.",
                    "time": "2026-12-16T05:03:00Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "pet-2",
                    "author_id": "me-1",
                    "message": "Можете скинуть актуальную таблицу и исходный вариант, чтобы сверить различия?",
                    "time": "2026-12-16T12:33:00Z",
                    "read_time": "2026-12-16T12:34:00Z",
                    "state": "read",
                    "type": 1
                }),
                json!({
                    "id": "pet-3",
                    "author_id": "u-petrova",
                    "message": "",
                    "time": "2026-12-16T16:31:00Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-pet-xls",
                        "name": "Номенклатура для проверки.xls",
                        "size": 2_306_867
                    }
                }),
                json!({
                    "id": "pet-4",
                    "author_id": "u-petrova",
                    "message": "",
                    "time": "2026-12-16T16:31:30Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-pet-xlsx",
                        "name": "Номенклатура_итог.xlsx",
                        "size": 450_150
                    }
                }),
                json!({
                    "id": "pet-5",
                    "author_id": "u-petrova",
                    "message": "+7 (900) 000-00-00 нужно настроить доступ к тестовому серверу",
                    "time": "2026-12-21T06:43:00Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "pet-6",
                    "author_id": "u-petrova",
                    "message": "у тебя есть регистрация на портале?",
                    "time": "2026-12-23T12:07:00Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "pet-7",
                    "author_id": "me-1",
                    "message": "Да, есть",
                    "time": "2026-12-23T12:08:00Z",
                    "read_time": "2026-12-23T12:08:20Z",
                    "state": "read",
                    "type": 1
                }),
                json!({
                    "id": "pet-8",
                    "author_id": "u-petrova",
                    "message": "напиши e-mail",
                    "time": "2026-12-23T12:08:40Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "pet-9",
                    "author_id": "me-1",
                    "message": "user@example.com",
                    "time": "2026-12-23T12:12:00Z",
                    "read_time": "2026-12-23T12:12:10Z",
                    "state": "read",
                    "edited": true,
                    "type": 1
                }),
                json!({
                    "id": "pet-10",
                    "author_id": "me-1",
                    "message": "support@example.com",
                    "time": "2026-12-23T12:41:00Z",
                    "read_time": "2026-12-23T12:41:10Z",
                    "state": "read",
                    "type": 1
                }),
            ],
        );

        // Group chat matching chat_group__default reference
        messages_by_id.insert(
            "conf-work".to_string(),
            vec![
                json!({
                    "id": "grp-1",
                    "author_id": "u-petrova",
                    "message": "<buhphone><name>u-petrova</name></buhphone>",
                    "time": "2026-12-17T08:50:00Z",
                    "state": "sent",
                    "type": 110
                }),
                json!({
                    "id": "grp-2",
                    "author_id": "u-petrova",
                    "message": "<buhphone><name>u-petrova</name><addname><member>me-1</member><member>u-sidorov</member><member>u-smirnov</member></addname></buhphone>",
                    "time": "2026-12-17T08:50:15Z",
                    "state": "sent",
                    "type": 113
                }),
                json!({
                    "id": "grp-3",
                    "author_id": "u-petrova",
                    "message": "",
                    "time": "2026-12-17T08:51:00Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-grp-docx",
                        "name": "Формализация проекта по разработке и запуску сервиса заполнения номенклатуры 1С.docx",
                        "size": 41062,
                        "url": format!("{base_url}demo-media/shot_a.png")
                    }
                }),
                json!({
                    "id": "grp-4",
                    "author_id": "u-petrova",
                    "message": "Коллеги, посмотрите, пожалуйста, документ и дайте обратную связь до пятницы.",
                    "time": "2026-12-17T08:52:00Z",
                    "state": "sent",
                    "type": 1,
                    "pinned": { "at": "2026-12-17T09:00:00Z", "by": "u-petrova", "for": "all" },
                    "reactions": {
                        "u-smirnov": { "at": "2026-12-17T09:01:00Z", "value": "👍" },
                        "me-1": { "at": "2026-12-17T09:02:00Z", "value": "👍" }
                    }
                }),
                json!({
                    "id": "grp-5",
                    "author_id": "u-smirnov",
                    "message": "Схема выглядит отлично, приложил диаграмму потока.",
                    "time": "2026-12-17T09:15:00Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-grp-chart",
                        "name": "diagram_flow.png",
                        "size": 148200,
                        "preview_link": img_chart_url,
                        "url": img_chart_url
                    }
                }),
                json!({
                    "id": "grp-6",
                    "author_id": "me-1",
                    "message": "Принято! Прототип на Rust + Slint уже почти готов, скину сборку на тест.",
                    "time": "2026-12-17T09:20:00Z",
                    "read_time": "2026-12-17T09:21:00Z",
                    "state": "read",
                    "type": 1,
                    "linked_message": {
                        "action": "reply",
                        "chat_type": "group",
                        "chat_id": "conf-work",
                        "message": {
                            "id": "grp-4",
                            "author_id": "u-petrova",
                            "message": "Коллеги, посмотрите, пожалуйста, документ и дайте обратную связь до пятницы.",
                            "time": "2026-12-17T08:52:00Z"
                        }
                    }
                }),
                json!({
                    "id": "grp-7",
                    "author_id": "u-smirnov",
                    "message": "Документация: https://slint.dev/docs\nПочта поддержки: user@example.com | Телефон: +7 (900) 000-00-00",
                    "time": "2026-12-17T09:25:00Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "grp-8",
                    "author_id": "u-smirnov",
                    "message": "Проверка **жирного**, *курсива*, ~~зачёркнутого~~ и `inline_code()` в одной строке.\n@Петрова Анна посмотри, пожалуйста, макет и отпишись.",
                    "time": "2026-12-17T09:26:00Z",
                    "state": "sent",
                    "type": 1
                }),
                json!({
                    "id": "grp-9",
                    "author_id": "me-1",
                    "message": "Привет 👍🔥😂🎉✅🚀 Отличная работа! Длинная ссылка:\nhttps://example.com/very/long/path/without/any/spaces/at/all/20261226/abcdefghijklmnopqrstuvwxyz0123456789/report_final_v2.pdf",
                    "time": "2026-12-17T09:27:00Z",
                    "read_time": "2026-12-17T09:28:00Z",
                    "state": "read",
                    "type": 1
                }),
            ],
        );

        // P2P chat with images (with caption and without caption), forward, deleted, audio
        messages_by_id.insert(
            "u-sidorov".to_string(),
            vec![
                json!({
                    "id": "sid-1",
                    "author_id": "u-sidorov",
                    "message": "Вот скриншот проблемы на тестовом стенде.",
                    "time": "2026-12-22T09:10:00Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-sid-img",
                        "name": "screenshot_with_caption.png",
                        "size": 648512,
                        "preview_link": img_a_url,
                        "url": img_a_url
                    }
                }),
                json!({
                    "id": "sid-2",
                    "author_id": "me-1",
                    "message": "",
                    "time": "2026-12-22T12:18:00Z",
                    "read_time": "2026-12-22T12:19:00Z",
                    "state": "read",
                    "type": 70,
                    "file_info": {
                        "id": "f-sid-img2",
                        "name": "screenshot_no_caption.png",
                        "size": 412000,
                        "preview_link": img_b_url,
                        "url": img_b_url
                    },
                    "reactions": {
                        "u-sidorov": { "at": "2026-12-22T12:20:00Z", "value": "🔥" }
                    }
                }),
                json!({
                    "id": "sid-3",
                    "author_id": "me-1",
                    "message": "Нужно настроить доступ к тестовому серверу",
                    "time": "2026-12-22T12:38:00Z",
                    "read_time": "2026-12-22T12:39:00Z",
                    "state": "read",
                    "type": 1,
                    "linked_message": {
                        "action": "forward",
                        "chat_type": "p2p",
                        "chat_id": "u-petrova",
                        "message": {
                            "id": "pet-5",
                            "author_id": "u-petrova",
                            "message": "Нужно настроить доступ к тестовому серверу",
                            "time": "2026-12-21T11:00:00Z"
                        }
                    }
                }),
                json!({
                    "id": "sid-4",
                    "author_id": "me-1",
                    "message": "черновик",
                    "time": "2026-12-22T12:44:00Z",
                    "state": "D",
                    "type": 1
                }),
                json!({
                    "id": "sid-5",
                    "author_id": "me-1",
                    "message": "",
                    "time": "2026-12-23T06:17:00Z",
                    "read_time": "2026-12-23T06:18:00Z",
                    "state": "read",
                    "type": 70,
                    "file_info": {
                        "id": "f-setup",
                        "name": "client-update.exe",
                        "size": 1048576
                    }
                }),
                json!({
                    "id": "sid-6",
                    "author_id": "u-sidorov",
                    "message": "Послушай комментарий по логам:",
                    "time": "2026-12-23T06:20:00Z",
                    "state": "sent",
                    "type": 70,
                    "file_info": {
                        "id": "f-voice",
                        "name": "voice_note.wav",
                        "size": 8044,
                        "url": format!("{base_url}demo-media/voice_note.wav"),
                        "audio_message": { "duration": 1, "signal": [2, 5, 8, 4, 9, 6, 3, 7] }
                    }
                }),
            ],
        );

        // Long chat with 1050 mixed messages for scroll benchmark
        let mut long_msgs = Vec::with_capacity(1050);
        let base_ts = Utc.with_ymd_and_hms(2026, 11, 25, 8, 0, 0).unwrap();
        for i in 0..1050 {
            let ts = base_ts + Duration::minutes(i as i64 * 8);
            let outgoing = i % 3 == 0;
            let author = if outgoing { "me-1" } else { "u-smirnov" };
            let mut m = json!({
                "id": format!("long-{i:04}"),
                "author_id": author,
                "message": format!("Сообщение #{i:04}: проверка плавной прокрутки списка Slint с картинками, файлами и ссылками https://example.com/docs/{i} 👍🔥"),
                "time": ts.to_rfc3339(),
                "state": if outgoing { "read" } else { "sent" },
                "type": 1
            });
            if outgoing {
                m["read_time"] = json!((ts + Duration::seconds(40)).to_rfc3339());
            }
            if i % 35 == 0 && i > 0 {
                let url = match (i / 35) % 3 {
                    0 => &img_a_url,
                    1 => &img_b_url,
                    _ => &img_chart_url,
                };
                m["file_info"] = json!({
                    "id": format!("f-long-img-{i}"),
                    "name": format!("snapshot_{i}.png"),
                    "size": 94500,
                    "preview_link": url,
                    "url": url
                });
                m["type"] = json!(2);
            } else if i % 25 == 0 && i > 0 {
                let ext = match (i / 25) % 3 {
                    0 => "docx",
                    1 => "pdf",
                    _ => "xlsx",
                };
                m["file_info"] = json!({
                    "id": format!("f-long-doc-{i}"),
                    "name": format!("report_{i}.{ext}"),
                    "size": 42000 + (i as u64 * 512)
                });
                m["type"] = json!(2);
            }
            long_msgs.push(m);
        }
        messages_by_id.insert("u-smirnov".to_string(), long_msgs);

        for (idx, (id, author, title_note, img_url)) in [
            ("u-kozlova", "u-kozlova", "Скриншот акта сверки по клиенту", &img_a_url),
            ("u-volkov", "u-volkov", "План миграции базы на PostgreSQL", &img_chart_url),
            ("u-morozov", "u-morozov", "Сеанс завершён", &img_b_url),
            ("u-novikova", "u-novikova", "ок", &img_a_url),
            ("u-biz-kuznetsov", "u-biz-kuznetsov", "Добрый день! Отправили акт сверки за ноябрь.", &img_a_url),
            ("u-biz-orlova", "me-1", "Спасибо, договор получили.", &img_b_url),
            ("conf-auto", "u-petrova", "Доброе утро! Подскажите статус по отчёту.", &img_chart_url),
            ("conf-support", "u-petrova", "Коллеги, нужно согласовать релизный график.", &img_b_url),
            ("conf-release", "u-petrova", "Проверили обновление на тестовом контуре.", &img_a_url),
            ("line-its", "me-1", "Спасибо за обращение на линию ИТС!", &img_chart_url),
            ("line-portal", "u-client-portal", "Заявка № 94 создана: уточните сроки обновления.", &img_a_url),
            ("line-buh", "u-client-buh", "Подскажите по закрытию квартала в 1С:Бухгалтерия.", &img_chart_url),
            ("line-tech", "u-client-tech", "Нужно настроить доступ к резервной базе.", &img_b_url),
        ]
        .iter()
        .enumerate()
        {
            messages_by_id.insert(
                (*id).to_string(),
                vec![
                    json!({
                        "id": format!("{id}-m1"),
                        "author_id": author,
                        "message": title_note,
                        "time": format!("2026-12-{:02}T10:{:02}:00Z", 12 + (idx % 12), 10 + idx * 3),
                        "state": "sent",
                        "type": 70,
                        "file_info": {
                            "id": format!("f-{id}"),
                            "name": format!("image_{id}.png"),
                            "size": 124000,
                            "preview_link": img_url,
                            "url": img_url
                        }
                    }),
                    json!({
                        "id": format!("{id}-m2"),
                        "author_id": "me-1",
                        "message": "Принял, посмотрю в ближайшее время.",
                        "time": format!("2026-12-{:02}T11:{:02}:00Z", 12 + (idx % 12), 15 + idx * 2),
                        "read_time": format!("2026-12-{:02}T11:{:02}:30Z", 12 + (idx % 12), 15 + idx * 2),
                        "state": "read",
                        "type": 1
                    }),
                ],
            );
        }

        let today_local = Local::now().date_naive();
        let bday_today = format!("1992-{:02}-{:02}", today_local.month(), today_local.day());
        let soon_date = today_local + Duration::days(3);
        let bday_soon = format!("1989-{:02}-{:02}", soon_date.month(), soon_date.day());

        let contacts = json!({
            "colleagues": [
                {
                    "agent": { "id": "u-petrova", "login": "petrova@example.com", "surname": "Петрова", "name": "Анна", "patronymic": "Сергеевна", "post": "Руководитель проектов", "birthday": bday_today, "avatar_small_url": ava_petrova_url },
                    "last_message": { "id": "pet-10", "author_id": "me-1", "message": "support@example.com", "time": "2026-12-23T12:41:00Z", "read_time": "2026-12-23T12:41:10Z", "state": "read", "type": 1 },
                    "unread_count": 0
                },
                {
                    "agent": { "id": "u-sidorov", "login": "sidorov@example.com", "surname": "Сидоров", "name": "Алексей", "patronymic": "Викторович", "post": "Специалист ИТС", "birthday": bday_soon, "avatar_small_url": ava_sidorov_url },
                    "last_message": { "id": "sid-5", "author_id": "me-1", "message": "", "file_info": {"name": "client-update.exe"}, "time": "2026-12-23T06:17:00Z", "read_time": "2026-12-23T06:18:00Z", "state": "read", "type": 70 },
                    "unread_count": 0
                },
                {
                    "agent": { "id": "u-smirnov", "login": "smirnov@example.com", "surname": "Смирнов", "name": "Дмитрий", "patronymic": "Олегович", "post": "Портал", "birthday": "1991-06-15", "avatar_small_url": ava_smirnov_url },
                    "last_message": { "id": "long-0619", "author_id": "me-1", "message": "image_2026-12-22.png", "time": "2026-12-22T12:20:00Z", "read_time": "2026-12-22T12:21:00Z", "state": "read", "type": 1 },
                    "unread_count": 2
                },
                {
                    "agent": { "id": "u-kozlova", "login": "kozlova@example.com", "surname": "Козлова", "name": "Мария", "patronymic": "Дмитриевна", "post": "Портал", "birthday": "0001-01-01" },
                    "last_message": { "id": "u-kozlova-m2", "author_id": "me-1", "message": "image_2026-12-04.png", "time": "2026-12-04T11:18:00Z", "read_time": "2026-12-04T11:20:00Z", "state": "read", "type": 1 },
                    "unread_count": 0
                },
                {
                    "agent": { "id": "u-morozov", "login": "morozov@example.com", "surname": "Морозов", "name": "Павел", "patronymic": "Игоревич", "post": "Портал" },
                    "last_message": { "id": "u-morozov-m1", "author_id": "me-1", "message": "Сеанс завершён", "time": "2026-12-03T10:20:00Z", "read_time": "2026-12-03T10:21:00Z", "state": "read", "type": 1 },
                    "unread_count": 0
                },
                {
                    "agent": { "id": "u-volkov", "login": "volkov@example.com", "surname": "Волков", "name": "Николай", "patronymic": "Андреевич", "post": "Портал" },
                    "last_message": { "id": "u-volkov-m2", "author_id": "me-1", "message": "image_2026-11-17.png", "time": "2026-11-17T09:15:00Z", "read_time": "2026-11-17T09:16:00Z", "state": "read", "type": 1 },
                    "unread_count": 0
                },
                {
                    "agent": { "id": "u-novikova", "login": "novikova@example.com", "surname": "Новикова", "name": "Елена", "patronymic": "Ивановна", "post": "Консультант" },
                    "last_message": { "id": "u-novikova-m1", "author_id": "u-novikova", "message": "ок", "time": "2026-11-12T08:40:00Z", "state": "sent", "type": 1 },
                    "unread_count": 0
                }
            ],
            "business_contacts": [
                {
                    "agent": { "id": "u-biz-kuznetsov", "login": "kuznetsov@example.org", "surname": "Кузнецов", "name": "Сергей", "patronymic": "Павлович", "post": "ООО «Альфа-Сервис»" },
                    "last_message": { "id": "biz-k-1", "author_id": "u-biz-kuznetsov", "message": "Добрый день! Отправили акт сверки за ноябрь.", "time": "2026-12-23T10:15:00Z", "state": "sent", "type": 1 },
                    "unread_count": 1
                },
                {
                    "agent": { "id": "u-biz-orlova", "login": "orlova@example.org", "surname": "Орлова", "name": "Татьяна", "patronymic": "Николаевна", "post": "АО «ТехноПарк»" },
                    "last_message": { "id": "biz-o-1", "author_id": "me-1", "message": "Спасибо, договор получили.", "time": "2026-12-20T14:30:00Z", "read_time": "2026-12-20T14:35:00Z", "state": "read", "type": 1 },
                    "unread_count": 0
                }
            ],
            "conferences": [
                {
                    "id": "conf-work",
                    "name": "Рабочая группа",
                    "notifications_enabled": true,
                    "members": [
                        { "agent_id": "me-1", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 2 },
                        { "agent_id": "u-petrova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-sidorov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-smirnov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 }
                    ],
                    "last_message": { "id": "grp-4", "author_id": "u-petrova", "message": "Формализация проекта по разработке...", "time": "2026-12-17T08:52:00Z", "state": "sent", "type": 1 },
                    "unread_count": 0
                },
                {
                    "id": "conf-auto",
                    "name": "Проект Автоматизация",
                    "members": [
                        { "agent_id": "me-1", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-petrova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 2 },
                        { "agent_id": "u-sidorov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-smirnov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-kozlova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-volkov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 }
                    ],
                    "last_message": { "id": "conf-auto-m1", "author_id": "u-petrova", "message": "Доброе утро! Подскажите статус по отчёту.", "time": "2026-12-16T07:50:00Z", "state": "sent", "type": 1 },
                    "unread_count": 3
                },
                {
                    "id": "conf-support",
                    "name": "Поддержка клиентов",
                    "members": [
                        { "agent_id": "me-1", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-petrova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 2 },
                        { "agent_id": "u-sidorov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-smirnov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-kozlova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-morozov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-volkov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-novikova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-extra-1", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-extra-2", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-extra-3", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 }
                    ],
                    "last_message": { "id": "conf-support-m1", "author_id": "u-petrova", "message": "Коллеги, нужно согласовать релизный график.", "time": "2026-12-15T06:20:00Z", "state": "sent", "type": 1 },
                    "unread_count": 0
                },
                {
                    "id": "conf-release",
                    "name": "Релизный канал",
                    "notifications_enabled": false,
                    "members": [
                        { "agent_id": "me-1", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 2 },
                        { "agent_id": "u-petrova", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-sidorov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-smirnov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 },
                        { "agent_id": "u-volkov", "join_time": "2026-12-01T08:00:00Z", "leave_time": null, "permission_level": 1 }
                    ],
                    "last_message": { "id": "conf-release-m1", "author_id": "u-petrova", "message": "Проверили обновление на тестовом контуре.", "time": "2026-12-14T10:11:00Z", "state": "sent", "type": 1 },
                    "unread_count": 0
                }
            ]
        });

        let lines = json!({
            "received": [
                {
                    "line": { "id": "line-its", "name": "Линия поддержки ИТС", "description": "Консультации 1С" },
                    "last_message": { "id": "line-its-m1", "author_id": "me-1", "message": "Спасибо за обращение на линию ИТС!", "time": "2026-12-18T11:30:00Z", "state": "read", "type": 1 },
                    "unread_count": 0
                }
            ],
            "provided": [
                {
                    "line": { "id": "line-portal", "name": "Портал", "description": "Альфа Консалт" },
                    "users": [
                        {
                            "agent": {
                                "id": "u-client-portal",
                                "name": "Демо",
                                "surname": "Клиент",
                                "patronymic": "",
                                "position": "Альфа Консалт"
                            },
                            "last_message": { "id": "lp-1", "author_id": "u-client-portal", "message": "Заявка № 94 создана: уточните сроки обновления.", "time": "2026-12-23T11:20:00Z", "state": "sent", "type": 1 },
                            "unread_count": 1
                        },
                        {
                            "agent": {
                                "id": "u-client-portal-2",
                                "name": "Ольга",
                                "surname": "Соколова",
                                "patronymic": "Ивановна",
                                "position": "ООО Альфа"
                            },
                            "last_message": { "id": "lp-2", "author_id": "u-client-portal-2", "message": "Спасибо, всё заработало!", "time": "2026-12-22T15:10:00Z", "state": "read", "type": 1 },
                            "unread_count": 0
                        }
                    ]
                },
                {
                    "line": { "id": "line-buh", "name": "1С:Бухгалтерия", "description": "Линия консультаций по бухгалтерии" },
                    "users": [
                        {
                            "agent": {
                                "id": "u-client-buh",
                                "name": "Елена",
                                "surname": "Морозова",
                                "patronymic": "Сергеевна",
                                "position": "ООО Вектор"
                            },
                            "last_message": { "id": "lb-1", "author_id": "u-client-buh", "message": "Подскажите по закрытию квартала в 1С:Бухгалтерия.", "time": "2026-12-23T09:40:00Z", "state": "sent", "type": 1 },
                            "unread_count": 2
                        }
                    ]
                },
                {
                    "line": { "id": "line-tech", "name": "Техподдержка", "description": "Технические вопросы и администрирование" },
                    "users": [
                        {
                            "agent": {
                                "id": "u-client-tech",
                                "name": "Андрей",
                                "surname": "Орлов",
                                "patronymic": "Петрович",
                                "position": "ЗАО Импульс"
                            },
                            "last_message": { "id": "lt-1", "author_id": "u-client-tech", "message": "Нужно настроить доступ к резервной базе.", "time": "2026-12-21T16:05:00Z", "state": "read", "type": 1 },
                            "unread_count": 0
                        }
                    ]
                }
            ]
        });

        let ticket_data = json!({
            "statuses": [
                { "id": "st-new", "owner_id": "org-1", "name": "Новая", "type": "NEW", "next_statuses": ["st-work", "st-cancel"], "is_deleted": false },
                { "id": "st-work", "owner_id": "org-1", "name": "Выполняется", "type": "WORK", "next_statuses": ["st-wait", "st-done", "st-cancel"], "is_deleted": false },
                { "id": "st-wait", "owner_id": "org-1", "name": "Приостановлена", "type": "SUSPENDED", "next_statuses": ["st-work", "st-done"], "is_deleted": false },
                { "id": "st-done", "owner_id": "org-1", "name": "Завершена", "type": "FINISHED", "next_statuses": [], "is_deleted": false },
                { "id": "st-cancel", "owner_id": "org-1", "name": "Отменена", "type": "CANCELLED", "next_statuses": [], "is_deleted": false }
            ],
            "channels": [
                { "id": "ch-chat", "owner_id": "org-1", "name": "1С-Коннект", "type": "CONNECT", "is_default": true, "is_deleted": false },
                { "id": "ch-phone", "owner_id": "org-1", "name": "Телефон", "type": "PHONE", "is_default": false, "is_deleted": false },
                { "id": "ch-email", "owner_id": "org-1", "name": "E-mail", "type": "EMAIL", "is_default": false, "is_deleted": false }
            ],
            "kinds": [
                { "id": "k-its", "owner_id": "org-1", "name": "Сопровождение ИТС", "types": ["t-consult", "t-update", "t-bug"], "lines": ["line-portal", "line-buh", "line-its"], "is_deleted": false },
                { "id": "k-data", "owner_id": "org-1", "name": "Внесение данных", "types": ["t-data", "t-bug"], "lines": ["line-portal", "line-buh"], "is_deleted": false },
                { "id": "k-tech", "owner_id": "org-1", "name": "Администрирование", "types": ["t-setup", "t-bug"], "lines": ["line-portal", "line-tech"], "is_deleted": false }
            ],
            "types": [
                { "id": "t-consult", "owner_id": "org-1", "name": "Консультация", "is_deleted": false },
                { "id": "t-update", "owner_id": "org-1", "name": "Обновление программ", "is_deleted": false },
                { "id": "t-bug", "owner_id": "org-1", "name": "Ошибка", "is_deleted": false },
                { "id": "t-data", "owner_id": "org-1", "name": "Внесение данных", "is_deleted": false },
                { "id": "t-setup", "owner_id": "org-1", "name": "Настройка доступа", "is_deleted": false }
            ]
        });

        let tickets = json!([
            {
                "id": "tk-86",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "86",
                "summary": "Внесение данных в справочник номенклатуры",
                "description": "Требуется загрузить обновлённый перечень позиций из таблицы заказчика.",
                "status": { "id": "st-work", "name": "Выполняется", "type": "in_work" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "high",
                "counterpart_initiator": { "id": "c-1", "short_name": "ООО \"Ромашка\"" },
                "executor": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                "creation_time": "2026-12-15T09:00:00Z",
                "update_time": "2026-12-26T10:15:00Z",
                "deadline": "2026-12-20T18:00:00Z",
                "unread_count": 1
            },
            {
                "id": "tk-94",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "94",
                "summary": "Настройка обмена с порталом",
                "description": "Настроить регулярную выгрузку документов обмена каждые 15 минут.",
                "status": { "id": "st-done", "name": "Завершена", "type": "finished" },
                "channel": { "id": "ch-phone", "name": "Телефон" },
                "priority": "low",
                "initiator": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                "counterpart_initiator": { "id": "c-2", "short_name": "ООО \"Вектор\"" },
                "executor": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "creation_time": "2026-12-16T08:00:00Z",
                "update_time": "2026-12-21T16:45:00Z",
                "deadline": "2026-12-22T18:00:00Z",
                "unread_count": 0
            },
            {
                "id": "tk-101",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "101",
                "summary": "Настроить доступ новому сотруднику",
                "description": "Нужен доступ к 1С:Бухгалтерия и почте.",
                "status": { "id": "st-new", "name": "Новая", "type": "new" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "normal",
                "initiator": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "counterpart_initiator": { "id": "c-3", "short_name": "ИП Соколова М.А." },
                "executor": { "id": "u-sidorov", "surname": "Сидоров", "name": "Алексей" },
                "creation_time": "2026-12-24T12:00:00Z",
                "update_time": "2026-12-24T12:30:00Z",
                "deadline": "2026-12-29T18:00:00Z",
                "unread_count": 0
            },
            {
                "id": "tk-105",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "105",
                "summary": "Обновить сертификат ЭДО",
                "description": "Требуется продлить и подключить новый сертификат ЭДО в 1С.",
                "status": { "id": "st-new", "name": "Новая", "type": "new" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "standard",
                "initiator": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                "counterpart_initiator": { "id": "c-1", "short_name": "ООО \"Ромашка\"" },
                "executor": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "creation_time": "2026-12-25T10:00:00Z",
                "update_time": "2026-12-25T11:00:00Z",
                "deadline": "2026-12-30T18:00:00Z",
                "unread_count": 0
            }
        ]);

        let mut ticket_details = std::collections::HashMap::new();
        ticket_details.insert(
            "tk-86".to_string(),
            json!({
                "id": "tk-86",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "86",
                "summary": "Внесение данных в справочник номенклатуры",
                "description": "Требуется загрузить обновлённый перечень позиций из таблицы заказчика и проверить реквизиты.",
                "status": { "id": "st-work", "name": "Выполняется", "type": "in_work" },
                "kind": { "id": "k-its", "name": "Внесение данных" },
                "type": { "id": "t-bug", "name": "Ошибка" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "high",
                "duration": 5400,
                "author": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "counterpart_initiator": { "id": "c-1", "short_name": "ООО \"Ромашка\"" },
                "executor": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                "creation_time": "2026-12-15T09:00:00Z",
                "update_time": "2026-12-26T10:15:00Z",
                "deadline": "2026-12-20T18:00:00Z",
                "history": [
                    { "type": "MESSAGE", "change_time": "2026-12-15T09:05:00Z", "new_value": "Добрый день! Прикладываем перечень позиций для загрузки.", "author_id": "u-smirnov", "id": "tm-1" },
                    { "type": "STAGE", "changed_field": "status", "change_time": "2026-12-15T09:30:00Z", "old_value": "Новая", "new_value": "Выполняется", "author_id": "me-1" },
                    { "type": "MESSAGE", "change_time": "2026-12-26T10:15:00Z", "new_value": "Проверил структуру файла, начинаю загрузку в тестовую базу.", "author_id": "me-1", "id": "tm-2" }
                ],
                "files": [
                    { "id": "tf-1", "name": "Перечень_номенклатуры.xlsx", "size": 48200, "author_id": "u-smirnov", "uploaded_at": "2026-12-15T09:05:00Z" }
                ]
            }),
        );
        ticket_details.insert(
            "tk-94".to_string(),
            json!({
                "id": "tk-94",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "94",
                "summary": "Настройка обмена с порталом",
                "description": "Настроить регулярную выгрузку документов обмена каждые 15 минут.",
                "status": { "id": "st-done", "name": "Завершена", "type": "finished" },
                "channel": { "id": "ch-phone", "name": "Телефон" },
                "priority": "low",
                "counterpart_initiator": { "id": "c-2", "short_name": "ООО \"Вектор\"" },
                "executor": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "creation_time": "2026-12-16T08:00:00Z",
                "update_time": "2026-12-21T16:45:00Z",
                "deadline": "2026-12-22T18:00:00Z",
                "history": [
                    { "type": "MESSAGE", "change_time": "2026-12-16T08:30:00Z", "new_value": "Согласовано окно настройки: суббота с 22:00 до 01:00.", "author_id": "u-kozlova", "id": "tm-94-1" },
                    { "type": "STAGE", "changed_field": "status", "change_time": "2026-12-21T16:40:00Z", "old_value": "Выполняется", "new_value": "Завершена", "author_id": "u-petrova" },
                    { "type": "MESSAGE", "change_time": "2026-12-21T16:45:00Z", "new_value": "Обмен настроен, регламентное задание активно.", "author_id": "u-petrova", "id": "tm-94-2" }
                ],
                "files": []
            }),
        );
        ticket_details.insert(
            "tk-101".to_string(),
            json!({
                "id": "tk-101",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "101",
                "summary": "Настроить доступ новому сотруднику",
                "description": "Нужен доступ к 1С:Бухгалтерия и корпоративной почте для нового сотрудника.",
                "status": { "id": "st-new", "name": "Новая", "type": "new" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "normal",
                "counterpart_initiator": { "id": "c-3", "short_name": "ИП Соколова М.А." },
                "executor": { "id": "u-sidorov", "surname": "Сидоров", "name": "Алексей" },
                "creation_time": "2026-12-24T12:00:00Z",
                "update_time": "2026-12-24T12:30:00Z",
                "deadline": "2026-12-29T18:00:00Z",
                "history": [
                    { "type": "MESSAGE", "change_time": "2026-12-24T12:05:00Z", "new_value": "Просим создать учётную запись с понедельника.", "author_id": "u-petrova", "id": "tm-101-1" },
                    { "type": "STAGE", "changed_field": "status", "change_time": "2026-12-24T12:20:00Z", "old_value": "Черновик", "new_value": "Новая", "author_id": "u-sidorov" },
                    { "type": "MESSAGE", "change_time": "2026-12-24T12:30:00Z", "new_value": "Заявка принята, уточняю роль доступа.", "author_id": "u-sidorov", "id": "tm-101-2" }
                ],
                "files": []
            }),
        );
        ticket_details.insert(
            "tk-105".to_string(),
            json!({
                "id": "tk-105",
                "owner_id": "org-1",
                "line_id": "line-its",
                "number": "105",
                "summary": "Обновить сертификат ЭДО",
                "description": "Требуется продлить и подключить новый сертификат ЭДО в 1С.",
                "status": { "id": "st-new", "name": "Новая", "type": "new" },
                "channel": { "id": "ch-chat", "name": "Чат" },
                "priority": "standard",
                "initiator": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
                "counterpart_initiator": { "id": "c-1", "short_name": "ООО \"Ромашка\"" },
                "executor": { "id": "u-petrova", "surname": "Петрова", "name": "Анна" },
                "creation_time": "2026-12-25T10:00:00Z",
                "update_time": "2026-12-25T11:00:00Z",
                "deadline": "2026-12-30T18:00:00Z",
                "history": [
                    { "type": "MESSAGE", "change_time": "2026-12-25T10:15:00Z", "new_value": "Срок действия текущего сертификата истекает в пятницу.", "author_id": "me-1", "id": "tm-105-1" }
                ],
                "files": []
            }),
        );

        Self {
            contacts,
            lines,
            messages_by_id,
            ticket_data,
            tickets,
            ticket_details,
            uploaded_ticket_files: std::collections::HashMap::new(),
            next_ticket_num: 106,
            active_sessions: vec![
                json!({
                    "token": "demo-token-valid",
                    "session_id": "demo-session-1",
                    "end_at": null,
                    "device_name": "Microsoft Windows 11 Pro build 22631 v5.5.6",
                    "location_name": "Москва, Россия",
                    "app_type": 1
                }),
                json!({
                    "token": "demo-token-android",
                    "session_id": "demo-session-2",
                    "end_at": null,
                    "device_name": "Samsung Galaxy S24 (api 34) v5.5.6 (1234)",
                    "location_name": "Москва, Россия",
                    "app_type": 3
                }),
                json!({
                    "token": "demo-token-mac",
                    "session_id": "demo-session-3",
                    "end_at": "2026-12-28T14:30:00+03:00",
                    "device_name": "Apple macOS 15.2 build 24C101 v5.5.6",
                    "location_name": "Санкт-Петербург, Россия",
                    "app_type": 6
                }),
            ],
            qr_counter: 0,
            img_shot_a: render_demo_card_png(480, 240, [29, 37, 56], [67, 167, 239], [86, 174, 84]),
            img_shot_b: render_demo_card_png(220, 360, [33, 41, 66], [239, 181, 95], [57, 84, 166]),
            img_chart: render_demo_card_png(520, 280, [24, 30, 48], [86, 174, 84], [29, 136, 213]),
            avatar_me: render_demo_avatar_png(190, [48, 132, 208], [218, 238, 255]),
            avatar_petrova: render_demo_avatar_png(96, [214, 92, 132], [250, 198, 214]),
            avatar_sidorov: render_demo_avatar_png(96, [66, 148, 214], [190, 228, 255]),
            avatar_smirnov: render_demo_avatar_png(96, [78, 168, 114], [198, 242, 214]),
            audio_wav: build_demo_wav_bytes(),
        }
    }

    fn media_for(&self, path: &str) -> (&'static str, &[u8]) {
        if path.ends_with(".wav") {
            ("audio/wav", &self.audio_wav)
        } else if path.contains("avatar_me") {
            ("image/png", &self.avatar_me)
        } else if path.contains("avatar_petrova") {
            ("image/png", &self.avatar_petrova)
        } else if path.contains("avatar_sidorov") {
            ("image/png", &self.avatar_sidorov)
        } else if path.contains("avatar_smirnov") {
            ("image/png", &self.avatar_smirnov)
        } else if path.contains("shot_b") {
            ("image/png", &self.img_shot_b)
        } else if path.contains("chart") {
            ("image/png", &self.img_chart)
        } else {
            ("image/png", &self.img_shot_a)
        }
    }

    fn query_messages(&self, id: &str, date_start: Option<&str>, limit: usize) -> Vec<Value> {
        let Some(all) = self.messages_by_id.get(id) else {
            return Vec::new();
        };
        let filtered: Vec<Value> = if let Some(ds) = date_start.filter(|s| !s.is_empty()) {
            all.iter()
                .filter(|m| {
                    m.get("time")
                        .and_then(|v| v.as_str())
                        .map(|t| t < ds)
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        } else {
            all.clone()
        };
        let start = filtered.len().saturating_sub(limit.max(1));
        filtered[start..].to_vec()
    }

    fn query_pinned(&self, id: &str) -> Vec<Value> {
        let Some(all) = self.messages_by_id.get(id) else {
            return Vec::new();
        };
        all.iter()
            .filter(|m| m.get("pinned").is_some_and(|v| !v.is_null()))
            .cloned()
            .collect()
    }

    fn apply_ticket_patch(&mut self, body: &str) -> String {
        let Ok(patch) = serde_json::from_str::<Value>(body) else {
            return "tx-noop".to_string();
        };
        let Some(tid) = patch.get("id").and_then(|v| v.as_str()) else {
            return "tx-noop".to_string();
        };
        let tx = format!("tx-{}", chrono::Utc::now().timestamp_millis());
        if let Some(detail) = self.ticket_details.get_mut(tid) {
            for field in ["summary", "description", "result", "priority", "deadline"] {
                if let Some(v) = patch.get(field) {
                    detail[field] = v.clone();
                }
            }
            if let Some(dur) = patch.get("duration") {
                detail["duration"] = dur.clone();
            }
            if let Some(sid) = patch.get("status_id").and_then(|v| v.as_str()) {
                if let Some(st) = self
                    .ticket_data
                    .get("statuses")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.iter().find(|s| s.get("id").and_then(|x| x.as_str()) == Some(sid)))
                {
                    detail["status"] = st.clone();
                }
            }
            if let Some(eid) = patch.get("executor_id").and_then(|v| v.as_str()) {
                let exec = match eid {
                    "me-1" => json!({ "id": "me-1", "surname": "Иванов", "name": "Иван" }),
                    "u-petrova" => json!({ "id": "u-petrova", "surname": "Петрова", "name": "Анна" }),
                    "u-sidorov" => json!({ "id": "u-sidorov", "surname": "Сидоров", "name": "Алексей" }),
                    other => json!({ "id": other, "surname": other, "name": "" }),
                };
                detail["executor"] = exec;
            }
            if let Some(kid) = patch.get("kind_id").and_then(|v| v.as_str()) {
                if let Some(k) = self
                    .ticket_data
                    .get("kinds")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.iter().find(|x| x.get("id").and_then(|s| s.as_str()) == Some(kid)))
                {
                    detail["kind"] = k.clone();
                }
            }
            if let Some(tyid) = patch.get("type_id").and_then(|v| v.as_str()) {
                if let Some(ty) = self
                    .ticket_data
                    .get("types")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.iter().find(|x| x.get("id").and_then(|s| s.as_str()) == Some(tyid)))
                {
                    detail["type"] = ty.clone();
                }
            }
            if let Some(cid) = patch.get("channel_id").and_then(|v| v.as_str()) {
                if let Some(ch) = self
                    .ticket_data
                    .get("channels")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.iter().find(|x| x.get("id").and_then(|s| s.as_str()) == Some(cid)))
                {
                    detail["channel"] = ch.clone();
                }
            }
            detail["transaction_id"] = json!(tx);
        }
        tx
    }

    fn ticket_detail(&self, id: &str) -> Value {
        self.ticket_details
            .get(id)
            .cloned()
            .unwrap_or_else(|| self.ticket_details.values().next().cloned().unwrap_or(json!({})))
    }

    fn search_ticket_clients(&self, query: &str) -> Value {
        let q = query.trim().to_lowercase();
        let all = [
            json!({ "id": "c-1", "short_name": "ООО \"Ромашка\"", "brand_name": "Ромашка", "region_name": "Москва" }),
            json!({ "id": "c-2", "short_name": "ООО \"Вектор\"", "brand_name": "Вектор", "region_name": "Екатеринбург" }),
            json!({ "id": "c-3", "short_name": "ООО \"Альфа Консалт\"", "brand_name": "Альфа Консалт", "region_name": "Самара" }),
            json!({ "id": "c-4", "short_name": "ЗАО \"Импульс\"", "brand_name": "Импульс", "region_name": "Казань" }),
        ];
        let matched: Vec<Value> = all
            .into_iter()
            .filter(|c| {
                q.is_empty()
                    || c.get("short_name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
                    || c.get("brand_name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect();
        Value::Array(matched)
    }

    fn search_line_users(&self, body: &str) -> Value {
        let req = serde_json::from_str::<Value>(body).unwrap_or_else(|_| json!({}));
        let q = req
            .get("q")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let line_id = req.get("line_id").and_then(Value::as_str).unwrap_or("");
        let all = vec![
            ("line-portal", json!({ "agent": { "id": "u-client-portal", "surname": "Клиент", "name": "Демо", "counterpart": { "id": "c-3", "short_name": "ООО \"Альфа Консалт\"" } } })),
            ("line-portal", json!({ "agent": { "id": "u-client-portal-2", "surname": "Соколова", "name": "Ольга", "patronymic": "Ивановна", "counterpart": { "id": "c-1", "short_name": "ООО \"Альфа\"" } } })),
            ("line-portal", json!({ "agent": { "id": "u-smirnov", "surname": "Смирнов", "name": "Алексей", "counterpart": { "id": "c-1", "short_name": "ООО \"Ромашка\"" } } })),
            ("line-buh", json!({ "agent": { "id": "u-client-buh", "surname": "Морозова", "name": "Елена", "patronymic": "Сергеевна", "counterpart": { "id": "c-2", "short_name": "ООО \"Вектор\"" } } })),
            ("line-tech", json!({ "agent": { "id": "u-client-tech", "surname": "Орлов", "name": "Андрей", "patronymic": "Петрович", "counterpart": { "id": "c-4", "short_name": "ЗАО \"Импульс\"" } } })),
        ];
        let users: Vec<Value> = all
            .into_iter()
            .filter(|(lid, item)| {
                let line_ok = line_id.is_empty() || *lid == line_id;
                if !line_ok {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let s = item.to_string().to_lowercase();
                s.contains(&q)
            })
            .map(|(_, item)| item)
            .collect();
        let total = users.len();
        json!({ "users": users, "total": total, "is_end": true })
    }

    fn create_ticket(&mut self, body: &str) -> Value {
        let req = serde_json::from_str::<Value>(body).unwrap_or_else(|_| json!({}));
        let id = req
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("tk-{}", self.next_ticket_num));
        let num = self.next_ticket_num;
        self.next_ticket_num += 1;
        let num_str = num.to_string();
        let tx = format!("tx-created-{num}");
        let now = Utc::now().to_rfc3339();

        let find_dict = |key: &str, target_id: &str| -> Value {
            self.ticket_data
                .get(key)
                .and_then(Value::as_array)
                .and_then(|arr| {
                    arr.iter()
                        .find(|x| x.get("id").and_then(Value::as_str) == Some(target_id))
                })
                .cloned()
                .unwrap_or_else(|| json!({ "id": target_id, "name": target_id }))
        };

        let status = find_dict("statuses", req.get("status_id").and_then(Value::as_str).unwrap_or("st-new"));
        let channel = find_dict("channels", req.get("channel_id").and_then(Value::as_str).unwrap_or("ch-chat"));
        let kind = find_dict("kinds", req.get("kind_id").and_then(Value::as_str).unwrap_or("k-its"));
        let ttype = find_dict("types", req.get("type_id").and_then(Value::as_str).unwrap_or("t-consult"));
        let line_id = req.get("line_id").and_then(Value::as_str).unwrap_or("line-portal");
        let exec_id = req.get("executor_id").and_then(Value::as_str).unwrap_or("me-1");
        let init_id = req.get("initiator_id").and_then(Value::as_str).unwrap_or("u-client-portal");
        let executor = match exec_id {
            "u-petrova" => json!({ "id": "u-petrova", "surname": "Петрова", "name": "Анна" }),
            "u-sidorov" => json!({ "id": "u-sidorov", "surname": "Сидоров", "name": "Алексей" }),
            _ => json!({ "id": "me-1", "surname": "Иванов", "name": "Иван" }),
        };
        let (initiator, counterpart) = match init_id {
            "u-client-portal-2" => (
                json!({ "id": "u-client-portal-2", "surname": "Соколова", "name": "Ольга" }),
                json!({ "id": "c-1", "short_name": "ООО \"Альфа\"" }),
            ),
            "u-client-buh" => (
                json!({ "id": "u-client-buh", "surname": "Морозова", "name": "Елена" }),
                json!({ "id": "c-2", "short_name": "ООО \"Вектор\"" }),
            ),
            "u-client-tech" => (
                json!({ "id": "u-client-tech", "surname": "Орлов", "name": "Андрей" }),
                json!({ "id": "c-4", "short_name": "ЗАО \"Импульс\"" }),
            ),
            "u-smirnov" => (
                json!({ "id": "u-smirnov", "surname": "Смирнов", "name": "Алексей" }),
                json!({ "id": "c-1", "short_name": "ООО \"Ромашка\"" }),
            ),
            _ => (
                json!({ "id": init_id, "surname": "Заявки", "name": "Заявки" }),
                json!({ "id": "c-3", "short_name": "ООО \"Альфа Консалт\"" }),
            ),
        };

        let summary = req.get("summary").and_then(Value::as_str).unwrap_or("");
        let description = req.get("description").and_then(Value::as_str).unwrap_or("");
        let result = req.get("result").and_then(Value::as_str);
        let priority = req.get("priority").and_then(Value::as_str).unwrap_or("STANDARD");
        let duration = req.get("duration").and_then(Value::as_i64).unwrap_or(0);
        let deadline = req.get("deadline").cloned().unwrap_or(Value::Null);

        let item = json!({
            "id": id,
            "owner_id": "org-1",
            "transaction_id": tx,
            "line_id": line_id,
            "number": num_str,
            "summary": summary,
            "description": description,
            "result": result,
            "status": status,
            "kind": kind,
            "type": ttype,
            "channel": channel,
            "priority": priority,
            "duration": duration,
            "deadline": deadline,
            "author": { "id": "me-1", "surname": "Иванов", "name": "Иван" },
            "initiator": initiator,
            "counterpart_initiator": counterpart,
            "executor": executor,
            "creation_time": now,
            "update_time": now,
            "is_subscribed": true,
            "subscription_type": "full",
            "unread_count": 0,
            "history": [
                { "type": "STAGE", "change_time": now, "new_value": status.get("id").and_then(Value::as_str).unwrap_or("st-new"), "author_id": "me-1" }
            ],
            "files": []
        });

        if let Some(arr) = self.tickets.as_array_mut() {
            arr.insert(0, item.clone());
        }
        self.ticket_details.insert(id.clone(), item);

        json!({ "id": id, "number": num_str, "transaction_id": tx })
    }

    fn upload_ticket_file(&mut self, base_url: &str, body_bytes: &[u8]) -> Value {
        let body_lossy = String::from_utf8_lossy(body_bytes);
        let extract_field = |field: &str| -> Option<String> {
            let marker = format!("name=\"{field}\"");
            let pos = body_lossy.find(&marker)?;
            let after = &body_lossy[pos + marker.len()..];
            let sep = after.find("\r\n\r\n")?;
            let val_start = &after[sep + 4..];
            let val_end = val_start.find("\r\n--").unwrap_or(val_start.len());
            Some(val_start[..val_end].trim().to_string())
        };
        let file_id = extract_field("id")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("tf-{}", Utc::now().timestamp_millis()));
        let file_name = extract_field("name")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "file.bin".to_string());
        let ticket_id = extract_field("request_id").unwrap_or_default();
        let hash = extract_field("md5").unwrap_or_default();

        // Extract raw payload bytes of part "data"
        let payload = extract_multipart_part_bytes(body_bytes, b"name=\"data\"")
            .unwrap_or_else(|| b"demo-uploaded-file".to_vec());
        let size = payload.len() as i64;
        self.uploaded_ticket_files.insert(file_id.clone(), payload);
        let url = format!("{base_url}app/api/v1/download/ticket/{file_id}");
        let now = Utc::now().to_rfc3339();

        if let Some(detail) = self.ticket_details.get_mut(&ticket_id) {
            if let Some(arr) = detail.get_mut("files").and_then(Value::as_array_mut) {
                arr.push(json!({
                    "id": file_id,
                    "author_id": "me-1",
                    "hash": hash,
                    "name": file_name,
                    "size": size,
                    "uploaded_at": now,
                    "url": url
                }));
            }
        }

        json!({
            "id": file_id,
            "file": file_id,
            "url": url,
            "size": size,
            "preview_hi_url": "",
            "preview_hi_sizes": ""
        })
    }

    fn delete_ticket_file(&mut self, ticket_id: &str, file_id: &str) {
        self.uploaded_ticket_files.remove(file_id);
        if let Some(detail) = self.ticket_details.get_mut(ticket_id) {
            if let Some(arr) = detail.get_mut("files").and_then(Value::as_array_mut) {
                arr.retain(|f| f.get("id").and_then(Value::as_str) != Some(file_id));
            }
        }
    }
}

async fn read_full_http_request(
    sock: &mut tokio::net::TcpStream,
) -> Result<(String, Vec<u8>), HttpReadError> {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = tokio::time::timeout(DEMO_READ_TIMEOUT, sock.read(&mut tmp))
            .await
            .map_err(|_| HttpReadError::ClosedOrTimeout)?
            .map_err(|_| HttpReadError::ClosedOrTimeout)?;
        if n == 0 {
            return Err(HttpReadError::ClosedOrTimeout);
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 256 * 1024 {
            return Err(HttpReadError::PayloadTooLarge);
        }
    };
    let headers_str = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut content_length: Option<usize> = None;
    for line in headers_str.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                let val = v.trim();
                match val.parse::<u64>() {
                    Ok(cl) if cl > MAX_DEMO_BODY_BYTES as u64 => {
                        return Err(HttpReadError::PayloadTooLarge);
                    }
                    Ok(cl) => {
                        content_length = Some(cl as usize);
                    }
                    Err(_) => {
                        if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()) {
                            return Err(HttpReadError::PayloadTooLarge);
                        }
                        return Err(HttpReadError::BadRequest);
                    }
                }
            }
        }
    }
    let is_chunked = headers_str.lines().any(|line| {
        line.split_once(':')
            .map(|(k, v)| {
                k.trim().eq_ignore_ascii_case("transfer-encoding")
                    && v.to_ascii_lowercase().contains("chunked")
            })
            .unwrap_or(false)
    });

    let mut body = raw[header_end..].to_vec();
    if let Some(cl) = content_length {
        if body.len() > MAX_DEMO_BODY_BYTES {
            return Err(HttpReadError::PayloadTooLarge);
        }
        while body.len() < cl {
            let n = tokio::time::timeout(DEMO_READ_TIMEOUT, sock.read(&mut tmp))
                .await
                .map_err(|_| HttpReadError::ClosedOrTimeout)?
                .map_err(|_| HttpReadError::ClosedOrTimeout)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
            if body.len() > MAX_DEMO_BODY_BYTES {
                return Err(HttpReadError::PayloadTooLarge);
            }
        }
        body.truncate(cl);
    } else if is_chunked {
        while !body.windows(5).any(|w| w == b"0\r\n\r\n") {
            let n = tokio::time::timeout(DEMO_READ_TIMEOUT, sock.read(&mut tmp))
                .await
                .map_err(|_| HttpReadError::ClosedOrTimeout)?
                .map_err(|_| HttpReadError::ClosedOrTimeout)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
            if body.len() > MAX_DEMO_BODY_BYTES {
                return Err(HttpReadError::PayloadTooLarge);
            }
        }
        body = decode_chunked_body(&body);
    }
    Ok((headers_str, body))
}

fn decode_chunked_body(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut idx = 0;
    while idx < raw.len() {
        let Some(rel) = raw[idx..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let len_str = std::str::from_utf8(&raw[idx..idx + rel]).unwrap_or("0");
        let len_hex = len_str.split(';').next().unwrap_or("0").trim();
        let Ok(chunk_len) = usize::from_str_radix(len_hex, 16) else {
            break;
        };
        idx += rel + 2;
        if chunk_len == 0 {
            break;
        }
        let end = (idx + chunk_len).min(raw.len());
        out.extend_from_slice(&raw[idx..end]);
        idx = (end + 2).min(raw.len());
    }
    out
}

fn extract_multipart_part_bytes(body: &[u8], marker: &[u8]) -> Option<Vec<u8>> {
    let pos = body.windows(marker.len()).position(|w| w == marker)?;
    let after = &body[pos + marker.len()..];
    let sep = after.windows(4).position(|w| w == b"\r\n\r\n")?;
    let data_start = &after[sep + 4..];
    let data_end = data_start
        .windows(4)
        .position(|w| w == b"\r\n--")
        .unwrap_or(data_start.len());
    Some(data_start[..data_end].to_vec())
}

fn build_demo_wav_bytes() -> Vec<u8> {
    let sample_rate: u32 = 8000;
    let num_samples: u32 = 4000; // 0.5 s gentle tone
    let data_len = num_samples * 2;
    let mut out = Vec::with_capacity((44 + data_len) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 6000.0) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn render_demo_card_png(w: u32, h: u32, bg: [u8; 3], accent1: [u8; 3], accent2: [u8; 3]) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(w, h, Rgba([bg[0], bg[1], bg[2], 255]));
    for y in 0..h {
        for x in 0..w {
            if y < 38 {
                img.put_pixel(x, y, Rgba([bg[0].saturating_add(16), bg[1].saturating_add(18), bg[2].saturating_add(24), 255]));
            }
            let bx = x as i32 - 36;
            let by = y as i32;
            if bx >= 0 && bx < (w as i32 - 72) && by >= 64 && by < (h as i32 - 36) {
                let col = bx / 46;
                let in_bar = (bx % 46) < 28;
                let bar_h = match col % 5 {
                    0 => 90,
                    1 => 150,
                    2 => 115,
                    3 => 175,
                    _ => 135,
                };
                if in_bar && by >= (h as i32 - 36 - bar_h) {
                    let c = if col % 2 == 0 { accent1 } else { accent2 };
                    img.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
                }
            }
        }
    }
    let mut buf = Cursor::new(Vec::new());
    let _ = img.write_to(&mut buf, ImageFormat::Png);
    buf.into_inner()
}

fn render_demo_avatar_png(size: u32, bg: [u8; 3], fg: [u8; 3]) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(size, size, Rgba([bg[0], bg[1], bg[2], 255]));
    let cx = size as f32 * 0.5;
    let head_cy = size as f32 * 0.37;
    let head_r = size as f32 * 0.19;
    let body_cy = size as f32 * 0.86;
    let body_rx = size as f32 * 0.34;
    let body_ry = size as f32 * 0.28;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32;
            let fy = y as f32;
            let dx_h = fx - cx;
            let dy_h = fy - head_cy;
            let in_head = dx_h * dx_h + dy_h * dy_h <= head_r * head_r;
            let dx_b = (fx - cx) / body_rx;
            let dy_b = (fy - body_cy) / body_ry;
            let in_body = dx_b * dx_b + dy_b * dy_b <= 1.0;
            if in_head || in_body {
                img.put_pixel(x, y, Rgba([fg[0], fg[1], fg[2], 255]));
            }
        }
    }
    let mut buf = Cursor::new(Vec::new());
    let _ = img.write_to(&mut buf, ImageFormat::Png);
    buf.into_inner()
}
