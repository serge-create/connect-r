use connect_core::{
    format_diagnostics_log, probe_hosts_parallel, target_from_url, HostCheckTarget,
};

use crate::events::AppEvent;
use crate::state::{build_active_sessions_vm, parse_iso_timestamp_utc, HostCheckItem};

use super::WorkerState;

impl WorkerState {
    pub(super) fn cmd_run_host_diagnostics_for_login(&self, login: Option<String>) {
        if let Some(ref demo_url) = self.demo_base_url {
            // In --demo mode, probe the in-process local demo server over TCP so
            // diagnostics work cleanly offline with real socket latency & log formatting.
            let mut targets: Vec<HostCheckTarget> = Vec::new();
            if let Some(t) = target_from_url("REST API (Demo)", demo_url) {
                targets.push(t);
            }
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
                let items: Vec<HostCheckItem> =
                    results.iter().map(HostCheckItem::from_result).collect();
                let log_text = format_diagnostics_log(&results);
                sink(AppEvent::HostDiagnosticsUpdated {
                    checking: false,
                    items,
                    log_text,
                });
            });
            return;
        }

        let static_targets = self
            .service
            .collect_diagnostic_targets(Some(&self.config.initial_server_url));
        let initial_items: Vec<HostCheckItem> = static_targets
            .iter()
            .map(HostCheckItem::checking)
            .collect();
        (self.sink)(AppEvent::HostDiagnosticsUpdated {
            checking: true,
            items: initial_items,
            log_text: String::new(),
        });

        let service = self.service.clone();
        let router_url = self.config.initial_server_url.clone();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            let targets = service
                .collect_diagnostic_targets_with_login(Some(&router_url), login.as_deref())
                .await;
            if targets.len() > static_targets.len() {
                let updated_items: Vec<HostCheckItem> =
                    targets.iter().map(HostCheckItem::checking).collect();
                sink(AppEvent::HostDiagnosticsUpdated {
                    checking: true,
                    items: updated_items,
                    log_text: String::new(),
                });
            }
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
            from_cache: false,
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
                    from_cache: false,
                });
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(err) => {
                let mut from_cache = self.active_sessions_current.is_some()
                    || !self.active_sessions_others.is_empty();
                if !from_cache {
                    if let Ok(cached_raw) = self.service.load_cached_active_sessions() {
                        if !cached_raw.is_empty() {
                            let (current, others) = build_active_sessions_vm(
                                &cached_raw,
                                &self.own_session_id,
                                self.connection.is_xmpp_connected(),
                            );
                            self.active_sessions_current = current;
                            self.active_sessions_others = others;
                            from_cache = true;
                        }
                    }
                }
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current: self.active_sessions_current.clone(),
                    others: self.active_sessions_others.clone(),
                    error: Some(err.user_message_ru()),
                    from_cache,
                });
            }
        }
    }

    pub(super) async fn cmd_refresh_active_sessions_silently(&mut self) {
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
                    from_cache: false,
                });
            }
            Err(err) if err.is_auth_failure() => {
                self.handle_auth_failure(err).await;
            }
            Err(_) => {}
        }
    }

    pub(super) async fn cmd_terminate_session(&mut self, token: String) {
        let trimmed = token.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let terminated_sid = self
            .active_sessions_others
            .iter()
            .find(|s| s.token == trimmed)
            .map(|s| s.session_id.clone());
        match self.service.terminate_active_session(Some(&trimmed)).await {
            Ok(()) => {
                self.active_sessions_others.retain(|s| s.token != trimmed);
                if let Some(sid) = terminated_sid.filter(|s| !s.is_empty()) {
                    let _ = self.service.prune_cached_active_session(&sid).await;
                }
                (self.sink)(AppEvent::ActiveSessionsUpdated {
                    loading: false,
                    current: self.active_sessions_current.clone(),
                    others: self.active_sessions_others.clone(),
                    error: None,
                    from_cache: false,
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
                    from_cache: false,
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
