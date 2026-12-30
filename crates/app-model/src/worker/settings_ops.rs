use connect_core::{
    format_diagnostics_log, probe_hosts_parallel, target_from_url, HostCheckTarget,
};

use crate::events::AppEvent;
use crate::state::{build_active_sessions_vm, parse_iso_timestamp_utc, HostCheckItem};

use super::WorkerState;

impl WorkerState {
    pub(super) fn cmd_run_host_diagnostics(&self) {
        let targets: Vec<HostCheckTarget> = if let Some(ref demo_url) = self.demo_base_url {
            // In --demo mode, probe the in-process local demo server over TCP so
            // diagnostics work cleanly offline with real socket latency & log formatting.
            let mut list = Vec::new();
            if let Some(t) = target_from_url("REST API (Demo)", demo_url) {
                list.push(t);
            }
            list
        } else {
            self.service
                .collect_diagnostic_targets(Some(&self.config.initial_server_url))
        };

        let initial_items: Vec<HostCheckItem> =
            targets.iter().map(HostCheckItem::checking).collect();
        (self.sink)(AppEvent::HostDiagnosticsUpdated {
            checking: true,
            items: initial_items,
            log_text: String::new(),
        });

        let sink = self.sink.clone();
        tokio::spawn(async move {
            let results = probe_hosts_parallel(targets).await;
            let items: Vec<HostCheckItem> = results.iter().map(HostCheckItem::from_result).collect();
            let log_text = format_diagnostics_log(&results);
            sink(AppEvent::HostDiagnosticsUpdated {
                checking: false,
                items,
                log_text,
            });
        });
    }

    pub(super) async fn cmd_load_active_sessions(&mut self) {
        (self.sink)(AppEvent::ActiveSessionsUpdated {
            loading: true,
            current: self.active_sessions_current.clone(),
            others: self.active_sessions_others.clone(),
            error: None,
        });

        match self.service.fetch_active_sessions().await {
            Ok(raw) => {
                let (current, others) = build_active_sessions_vm(
                    &raw,
                    &self.own_session_id,
                    self.connection.is_xmpp_connected(),
                );
                self.active_sessions_current = current.clone();
                self.active_sessions_others = others.clone();
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current,
                    others,
                    error: None,
                });
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current: self.active_sessions_current.clone(),
                    others: self.active_sessions_others.clone(),
                    error: Some(err.user_message_ru()),
                });
            }
        }
    }

    pub(super) async fn cmd_terminate_session(&mut self, token: String) {
        let trimmed = token.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        match self.service.terminate_active_session(Some(&trimmed)).await {
            Ok(()) => {
                self.active_sessions_others.retain(|s| s.token != trimmed);
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current: self.active_sessions_current.clone(),
                    others: self.active_sessions_others.clone(),
                    error: None,
                });
                (self.sink)(AppEvent::InfoToast("Сессия на устройстве завершена".to_string()));
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
            }
        }
    }

    pub(super) async fn cmd_terminate_all_other_sessions(&mut self) {
        match self.service.terminate_active_session(None).await {
            Ok(()) => {
                self.active_sessions_others.clear();
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current: self.active_sessions_current.clone(),
                    others: Vec::new(),
                    error: None,
                });
                (self.sink)(AppEvent::InfoToast(
                    "Все остальные сессии завершены".to_string(),
                ));
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                (self.sink)(AppEvent::ErrorToast(err.user_message_ru()));
            }
        }
    }

    pub(super) async fn cmd_request_login_qr(&mut self) {
        (self.sink)(AppEvent::LoginQrUpdated {
            loading: true,
            payload: None,
            expired_at_ms: None,
            error: None,
        });

        match self.service.fetch_login_qr_token().await {
            Ok(resp) => {
                let tok = resp.token.trim();
                if tok.is_empty() {
                    (self.sink)(AppEvent::LoginQrUpdated {
                        loading: false,
                        payload: None,
                        expired_at_ms: None,
                        error: Some("Сервер вернул пустой QR-токен".to_string()),
                    });
                    return;
                }
                let payload = format!("connect::{tok}");
                let expired_at_ms =
                    parse_iso_timestamp_utc(&resp.expired_at).map(|dt| dt.timestamp_millis());
                (self.sink)(AppEvent::LoginQrUpdated {
                    loading: false,
                    payload: Some(payload),
                    expired_at_ms,
                    error: None,
                });
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                (self.sink)(AppEvent::LoginQrUpdated {
                    loading: false,
                    payload: None,
                    expired_at_ms: None,
                    error: Some(err.user_message_ru()),
                });
            }
        }
    }
}
