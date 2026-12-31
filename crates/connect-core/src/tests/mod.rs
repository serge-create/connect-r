mod auth;
mod basic;
mod files;
mod import_session;
mod security_r1;
mod storage;
mod tickets;
mod wave3;
mod xmpp_ws;
mod xmpp_xml;

use std::path::Path;
use std::sync::Arc;

use crate::{ConnectService, LocalStore, MemorySecretStore, SecretStore, SessionSecrets, SessionState};

pub(super) fn open_test_service(db_path: &Path) -> ConnectService {
    let secrets = Arc::new(MemorySecretStore::new());
    ConnectService::open_with_secret_store(db_path, secrets).unwrap()
}

pub(super) fn open_test_service_with_session(
    db_path: &Path,
    session: &SessionState,
) -> (ConnectService, Arc<MemorySecretStore>) {
    let secrets = Arc::new(MemorySecretStore::new());
    let store = LocalStore::open(db_path).unwrap();
    store.save_session(session).unwrap();
    drop(store);
    let svc = ConnectService::open_with_secret_store(db_path, secrets.clone()).unwrap();
    if session.remember_me && !session.token.trim().is_empty() {
        secrets
            .set_session_secrets(
                svc.secret_account(),
                &SessionSecrets {
                    token: session.token.clone(),
                    xmpp_password: (!session.xmpp_password.trim().is_empty())
                        .then(|| session.xmpp_password.clone()),
                },
            )
            .unwrap();
    }
    (svc, secrets)
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    use tokio::io::AsyncReadExt;
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buf[..pos]).to_string();
            let content_len = headers
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            let body_start = pos + 4;
            while buf.len() < body_start + content_len {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            let end = (body_start + content_len).min(buf.len());
            return (headers, buf[body_start..end].to_vec());
        }
    }
    (String::from_utf8_lossy(&buf).to_string(), Vec::new())
}

async fn write_http_response(
    sock: &mut tokio::net::TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) {
    use tokio::io::AsyncWriteExt;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(body).await;
    let _ = sock.shutdown().await;
}

fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k.trim().eq_ignore_ascii_case(name) {
            Some(v.trim())
        } else {
            None
        }
    })
}
