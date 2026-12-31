use std::sync::atomic::Ordering;

use tokio::sync::{mpsc, watch};
use tracing::{info, warn};

use crate::api::{fs_base_url, md5_hex, normalize_base_url, xmpp_ws_url};
use crate::diagnostics::extract_targets_from_servers;
use crate::error::ConnectError;
use crate::models::{
    ActiveSessionResponse, AuthSessionResponse, AuthorizationQrCodeResponse, SessionState,
};
use crate::secrets::SessionSecrets;
use crate::xmpp::{run_xmpp_loop, XmppConfig, XmppTimings};
use crate::DEFAULT_ROUTER_URL;

use super::{non_empty_opt, ConnectService, XmppHandle};

impl ConnectService {
    pub async fn login(
        &self,
        router_url: &str,
        login: &str,
        password: &str,
        remember_me: bool,
    ) -> Result<SessionState, ConnectError> {
        let trimmed_login = login.trim();
        if trimmed_login.is_empty() {
            return Err(ConnectError::EmptyLogin);
        }
        if password.is_empty() {
            return Err(ConnectError::EmptyPassword);
        }

        let normalized_router = normalize_base_url(router_url)?;
        let route = self.api.resolve_route(&normalized_router, trimmed_login).await?;
        let rest_url = normalize_base_url(&route.rest)?;

        let password_hash = md5_hex(password);
        let login_resp = self
            .api
            .login(&rest_url, trimmed_login, &password_hash)
            .await?;

        let mut session = SessionState {
            router_url: normalized_router,
            rest_url: rest_url.clone(),
            login: trimmed_login.to_string(),
            // Never persist password hashes to SQLite or OS keyring.
            password_md5: None,
            agent_id: login_resp.agent_id.clone(),
            user_display_name: trimmed_login.to_string(),
            token: login_resp.token,
            remember_me,
            is_imported: false,
            ..SessionState::default()
        };

        let mut session_endpoints = Vec::new();
        match self
            .api
            .fetch_auth_session(&rest_url, &session.token)
            .await
        {
            Ok(auth_session) => {
                if fs_base_url(&auth_session.servers).is_none() {
                    warn!("Auth session does not contain an FS endpoint");
                }
                session_endpoints = extract_targets_from_servers(&auth_session.servers);
                self.set_session_endpoints(session_endpoints.clone());
                apply_auth_session_to_state(&auth_session, &mut session);
            }
            Err(e) => {
                warn!(error = %e, "Auth session metadata request failed, continuing with login token");
            }
        }

        let agent_id = session.agent_id.clone();
        let display_name = session.user_display_name.clone();
        let own_avatar_url = session.user_avatar_url.clone();

        {
            let session_c = session.clone();
            let secret_store = self.secret_store.clone();
            let account = self.secret_account.clone();
            let endpoints_c = session_endpoints.clone();
            if session.remember_me {
                let secrets = SessionSecrets {
                    token: session_c.token.clone(),
                    xmpp_password: non_empty_opt(&session_c.xmpp_password),
                };
                self.set_volatile_session(None);
                self.with_store_blocking(move |store| {
                    let prev_agent = store
                        .load_session()?
                        .map(|s| s.agent_id)
                        .unwrap_or_default();
                    if prev_agent.is_empty() || prev_agent != agent_id {
                        store.clear_session_and_cache()?;
                    }
                    secret_store.set_session_secrets(&account, &secrets)?;
                    store.save_session(&session_c)?;
                    if !endpoints_c.is_empty() {
                        store.save_session_endpoints(&endpoints_c)?;
                    }
                    store.upsert_agents_with_avatars(&[(agent_id, display_name, own_avatar_url)])?;
                    Ok(())
                })
                .await?;
            } else {
                self.set_volatile_session(Some(session_c));
                self.with_store_blocking(move |store| {
                    let prev_agent = store
                        .load_session()?
                        .map(|s| s.agent_id)
                        .unwrap_or_default();
                    let secret_res = secret_store.delete_session_secrets(&account);
                    if prev_agent.is_empty() || prev_agent != agent_id {
                        store.clear_session_and_cache()?;
                    } else {
                        store.clear_session()?;
                    }
                    store.upsert_agents_with_avatars(&[(agent_id, display_name, own_avatar_url)])?;
                    if let Err(ref e) = secret_res {
                        warn!(error = %e, "Failed to delete session secrets for remember_me=false login");
                    }
                    secret_res
                })
                .await?;
            }
        }
        self.session_gen.fetch_add(1, Ordering::SeqCst);

        info!(login = %session.login, rest_url = %session.rest_url, "Login succeeded");
        Ok(session)
    }

    /// Authenticates using an existing Bearer token (for example imported from
    /// original 1C-Connect Desktop's `shared.settings`) without calling
    /// `POST v1/auth/login/`. Validates the token via `POST v1/auth/session/`
    /// before saving anything to local storage.
    pub async fn login_with_token(
        &self,
        router_url: &str,
        rest_url: Option<&str>,
        login: &str,
        token: &str,
        agent_id_hint: Option<&str>,
        is_imported: bool,
    ) -> Result<SessionState, ConnectError> {
        let trimmed_login = login.trim();
        if trimmed_login.is_empty() {
            return Err(ConnectError::EmptyLogin);
        }
        let trimmed_token = token.trim();
        if trimmed_token.is_empty() {
            return Err(ConnectError::TokenExpired);
        }

        let router_input = if router_url.trim().is_empty() {
            DEFAULT_ROUTER_URL
        } else {
            router_url
        };
        let normalized_router = normalize_base_url(router_input)?;

        let resolved_rest_url = match rest_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(url) => normalize_base_url(url)?,
            None => {
                let route = self
                    .api
                    .resolve_route(&normalized_router, trimmed_login)
                    .await?;
                normalize_base_url(&route.rest)?
            }
        };

        // Validate token and fetch session metadata BEFORE persisting anything.
        let auth_session = self
            .api
            .fetch_auth_session(&resolved_rest_url, trimmed_token)
            .await?;

        let mut session = SessionState {
            router_url: normalized_router,
            rest_url: resolved_rest_url,
            login: trimmed_login.to_string(),
            password_md5: None,
            agent_id: agent_id_hint
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_default()
                .to_string(),
            user_display_name: trimmed_login.to_string(),
            token: trimmed_token.to_string(),
            remember_me: true,
            is_imported,
            ..SessionState::default()
        };
        let session_endpoints = extract_targets_from_servers(&auth_session.servers);
        self.set_session_endpoints(session_endpoints.clone());
        apply_auth_session_to_state(&auth_session, &mut session);

        let agent_id = session.agent_id.clone();
        let display_name = session.user_display_name.clone();
        let own_avatar_url = session.user_avatar_url.clone();

        {
            let session_c = session.clone();
            let secrets = SessionSecrets {
                token: session_c.token.clone(),
                xmpp_password: non_empty_opt(&session_c.xmpp_password),
            };
            let secret_store = self.secret_store.clone();
            let account = self.secret_account.clone();
            let endpoints_c = session_endpoints.clone();
            self.set_volatile_session(None);
            self.with_store_blocking(move |store| {
                let prev_agent = store
                    .load_session()?
                    .map(|s| s.agent_id)
                    .unwrap_or_default();
                if prev_agent.is_empty() || prev_agent != agent_id {
                    store.clear_session_and_cache()?;
                }
                secret_store.set_session_secrets(&account, &secrets)?;
                store.save_session(&session_c)?;
                store.save_session_endpoints(&endpoints_c)?;
                if !agent_id.is_empty() {
                    store.upsert_agents_with_avatars(&[(agent_id, display_name, own_avatar_url)])?;
                }
                Ok(())
            })
            .await?;
        }
        self.session_gen.fetch_add(1, Ordering::SeqCst);

        info!(
            login = %session.login,
            rest_url = %session.rest_url,
            is_imported = session.is_imported,
            "Token login succeeded"
        );
        Ok(session)
    }

    /// Imports an active session from original 1C-Connect Desktop's
    /// `shared.settings` and validates it against `POST v1/auth/session/`.
    pub async fn login_from_original_connect(
        &self,
        router_url: &str,
    ) -> Result<SessionState, ConnectError> {
        let detected = self
            .detect_original_session()
            .await?
            .ok_or(ConnectError::OriginalSessionNotFound)?;

        let rest_hint = if detected.api_url.trim().is_empty() {
            None
        } else {
            Some(detected.api_url.as_str())
        };
        let agent_hint = if detected.user_id.trim().is_empty() {
            None
        } else {
            Some(detected.user_id.as_str())
        };

        self.login_with_token(
            router_url,
            rest_hint,
            &detected.login,
            &detected.token,
            agent_hint,
            true,
        )
        .await
    }

    /// Refreshes `session_id`, `fs_url`, and XMPP credentials using the current
    /// Bearer token via `POST v1/auth/session/` without requiring a password
    /// (equivalent to original `AuthInteractor.handleOldSession`).
    pub async fn refresh_session_metadata(&self) -> Result<SessionState, ConnectError> {
        self.refresh_session_metadata_inner(true).await
    }

    pub(crate) async fn refresh_session_metadata_inner(
        &self,
        restart_realtime: bool,
    ) -> Result<SessionState, ConnectError> {
        let gen_before = self.session_gen.load(Ordering::SeqCst);
        let mut updated = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        if updated.token.trim().is_empty() {
            return Err(ConnectError::TokenExpired);
        }

        let auth_session = self
            .api
            .fetch_auth_session(&updated.rest_url, &updated.token)
            .await?;

        let session_endpoints = extract_targets_from_servers(&auth_session.servers);
        self.set_session_endpoints(session_endpoints.clone());
        apply_auth_session_to_state(&auth_session, &mut updated);
        let own_avatar_url = updated.user_avatar_url.clone();
        updated.password_md5 = None;

        if self.session_gen.load(Ordering::SeqCst) != gen_before {
            return Err(ConnectError::NotAuthenticated);
        }
        {
            let updated_c = updated.clone();
            let secret_store = self.secret_store.clone();
            let account = self.secret_account.clone();
            let endpoints_c = session_endpoints.clone();
            if updated_c.remember_me {
                let secrets = SessionSecrets {
                    token: updated_c.token.clone(),
                    xmpp_password: non_empty_opt(&updated_c.xmpp_password),
                };
                self.with_store_blocking(move |store| {
                    if store.load_session()?.is_none() {
                        return Err(ConnectError::NotAuthenticated);
                    }
                    secret_store.set_session_secrets(&account, &secrets)?;
                    store.save_session(&updated_c)?;
                    store.save_session_endpoints(&endpoints_c)?;
                    if !updated_c.agent_id.is_empty() {
                        let _ = store.upsert_agents_with_avatars(&[(
                            updated_c.agent_id,
                            updated_c.user_display_name,
                            own_avatar_url,
                        )]);
                    }
                    Ok(())
                })
                .await?;
            } else {
                if self.get_volatile_session().is_none() {
                    return Err(ConnectError::NotAuthenticated);
                }
                self.set_volatile_session(Some(updated_c.clone()));
                self.with_store_blocking(move |store| {
                    if !updated_c.agent_id.is_empty() {
                        let _ = store.upsert_agents_with_avatars(&[(
                            updated_c.agent_id,
                            updated_c.user_display_name,
                            own_avatar_url,
                        )]);
                    }
                    Ok(())
                })
                .await?;
            }
        }

        if restart_realtime {
            self.restart_realtime_if_active(&updated);
        }
        info!(login = %updated.login, "Session metadata refreshed via v1/auth/session/");
        Ok(updated)
    }

    fn restart_realtime_if_active(&self, updated: &SessionState) {
        if let Ok(mut rt_state) = self.realtime.lock() {
            if let Some((rt, events)) = rt_state.sink.clone() {
                if let Some(old) = rt_state.handle.take() {
                    old.stop();
                }
                if let Some(cfg) = XmppConfig::from_session(updated) {
                    let (shutdown_tx, shutdown_rx) = watch::channel(false);
                    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
                    let svc = self.clone();
                    let task = rt.spawn(async move {
                        run_xmpp_loop(cfg, XmppTimings::default(), svc, events, cmd_rx, shutdown_rx)
                            .await;
                    });
                    rt_state.handle = Some(XmppHandle {
                        shutdown_tx,
                        cmd_tx,
                        task,
                    });
                } else {
                    rt_state.sink = None;
                }
            }
        }
    }

    pub async fn try_reauthenticate(&self) -> Result<SessionState, ConnectError> {
        let gen_before = self.session_gen.load(Ordering::SeqCst);
        let saved = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        if !saved.is_imported {
            // Password hashes are never persisted on disk or keyring; once the
            // server revokes the Bearer token, the user must re-authenticate.
            return Err(ConnectError::TokenExpired);
        }

        let detected = match self.detect_original_session().await {
            Ok(Some(d)) => d,
            Ok(None) => return Err(ConnectError::TokenExpired),
            Err(e) => {
                warn!(error = %e, "Failed to re-read original 1C-Connect session during reauth");
                return Err(ConnectError::TokenExpired);
            }
        };
        if detected.token.trim().is_empty() || detected.token.trim() == saved.token.trim() {
            return Err(ConnectError::TokenExpired);
        }
        let rest_url = if !detected.api_url.trim().is_empty() {
            normalize_base_url(&detected.api_url).unwrap_or_else(|_| saved.rest_url.clone())
        } else {
            saved.rest_url.clone()
        };
        let auth_session = self
            .api
            .fetch_auth_session(&rest_url, detected.token.trim())
            .await?;

        let mut updated = saved;
        updated.rest_url = rest_url;
        updated.token = detected.token.trim().to_string();
        updated.password_md5 = None;
        if !detected.login.trim().is_empty() {
            updated.login = detected.login.trim().to_string();
        }
        if !detected.user_id.trim().is_empty() && auth_session.user.agent.id.trim().is_empty() {
            updated.agent_id = detected.user_id.trim().to_string();
        }
        let session_endpoints = extract_targets_from_servers(&auth_session.servers);
        self.set_session_endpoints(session_endpoints.clone());
        apply_auth_session_to_state(&auth_session, &mut updated);

        if self.session_gen.load(Ordering::SeqCst) != gen_before {
            return Err(ConnectError::NotAuthenticated);
        }
        {
            let updated_c = updated.clone();
            let secrets = SessionSecrets {
                token: updated_c.token.clone(),
                xmpp_password: non_empty_opt(&updated_c.xmpp_password),
            };
            let secret_store = self.secret_store.clone();
            let account = self.secret_account.clone();
            let endpoints_c = session_endpoints.clone();
            self.with_store_blocking(move |store| {
                if store.load_session()?.is_none() {
                    return Err(ConnectError::NotAuthenticated);
                }
                secret_store.set_session_secrets(&account, &secrets)?;
                store.save_session(&updated_c)?;
                store.save_session_endpoints(&endpoints_c)?;
                Ok(())
            })
            .await?;
        }
        self.restart_realtime_if_active(&updated);
        info!(login = %updated.login, "Imported session refreshed from updated original 1C-Connect token");
        Ok(updated)
    }

    /// Re-authenticates an expired token with singleflight locking so concurrent
    /// `401` responses do not trigger duplicate refresh requests. When no
    /// refresh is possible (the normal case for non-imported sessions), clears
    /// SQLite session metadata, cached data, and OS keyring secrets cleanly and
    /// returns [`ConnectError::TokenExpired`].
    pub(super) async fn reauth_or_clear(&self, failed_token: &str) -> Result<SessionState, ConnectError> {
        let _guard = self.reauth_lock.lock().await;
        if let Some(current) = self.load_saved_session()? {
            if !current.token.is_empty() && current.token != failed_token {
                return Ok(current);
            }
        }
        match self.try_reauthenticate().await {
            Ok(session) => Ok(session),
            Err(err) => {
                if err.is_auth_failure() {
                    self.session_gen.fetch_add(1, Ordering::SeqCst);
                    self.stop_realtime();
                    self.set_volatile_session(None);
                    self.set_session_endpoints(Vec::new());
                    let secret_store = self.secret_store.clone();
                    let account = self.secret_account.clone();
                    let _ = self
                        .with_store_blocking(move |store| {
                            let _ = secret_store.delete_session_secrets(&account);
                            store.clear_session_and_cache()
                        })
                        .await;
                }
                Err(err)
            }
        }
    }

    /// Loads the active session and runs `op`, retrying once with a refreshed
    /// session if `op` fails with [`ConnectError::TokenExpired`].
    pub(super) async fn with_reauth<F, Fut, T>(&self, op: F) -> Result<T, ConnectError>
    where
        F: FnMut(SessionState) -> Fut,
        Fut: std::future::Future<Output = Result<T, ConnectError>>,
    {
        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        self.with_reauth_for(&session, op).await
    }

    /// Runs `op` with an already-loaded `session`, retrying once with a refreshed
    /// session if `op` fails with [`ConnectError::TokenExpired`].
    pub(super) async fn with_reauth_for<F, Fut, T>(
        &self,
        session: &SessionState,
        mut op: F,
    ) -> Result<T, ConnectError>
    where
        F: FnMut(SessionState) -> Fut,
        Fut: std::future::Future<Output = Result<T, ConnectError>>,
    {
        match op(session.clone()).await {
            Ok(val) => Ok(val),
            Err(ConnectError::TokenExpired) => {
                let refreshed = self.reauth_or_clear(&session.token).await?;
                op(refreshed).await
            }
            Err(e) => Err(e),
        }
    }

    pub async fn logout(&self) -> Result<(), ConnectError> {
        let _guard = self.reauth_lock.lock().await;
        self.session_gen.fetch_add(1, Ordering::SeqCst);
        self.stop_realtime();
        let active_session = self.load_saved_session()?;
        self.set_volatile_session(None);
        self.set_session_endpoints(Vec::new());
        if let Some(session) = active_session {
            if session.is_imported {
                info!(
                    login = %session.login,
                    "Imported session: skipping remote POST v1/auth/logout/ to keep original 1C-Connect logged in"
                );
            } else if let Err(e) = self.api.logout(&session.rest_url, &session.token).await {
                warn!(error = %e, "Remote logout failed, clearing local state anyway");
            }
        }
        let secret_store = self.secret_store.clone();
        let account = self.secret_account.clone();
        self.with_store_blocking(move |store| {
            let secret_res = secret_store.delete_session_secrets(&account);
            let db_res = store.clear_session_and_cache();
            if let Err(ref e) = secret_res {
                warn!(error = %e, "Failed to delete session secrets during logout; SQLite cache cleared");
            }
            db_res?;
            secret_res
        })
        .await?;
        Ok(())
    }

    pub fn clear_local_session_only(&self) -> Result<(), ConnectError> {
        self.session_gen.fetch_add(1, Ordering::SeqCst);
        self.stop_realtime();
        self.set_volatile_session(None);
        self.set_session_endpoints(Vec::new());
        let secret_res = self
            .secret_store
            .delete_session_secrets(&self.secret_account);
        let db_res = self.lock_store()?.clear_session();
        if let Err(ref e) = secret_res {
            warn!(error = %e, "Failed to delete session secrets during clear_local_session_only; SQLite session cleared");
        }
        db_res?;
        secret_res
    }

    /// Clears local session metadata, SQLite cache, and OS keyring secrets
    /// without performing a remote logout request (used on forced logout such
    /// as XMPP `NeedLogout` / `UserRemoved`). SQLite is always cleared even if
    /// deleting secrets from the OS keyring returns an error.
    pub fn clear_local_session_and_cache(&self) -> Result<(), ConnectError> {
        self.session_gen.fetch_add(1, Ordering::SeqCst);
        self.stop_realtime();
        self.set_volatile_session(None);
        self.set_session_endpoints(Vec::new());
        let secret_res = self
            .secret_store
            .delete_session_secrets(&self.secret_account);
        let db_res = self.lock_store()?.clear_session_and_cache();
        if let Err(ref e) = secret_res {
            warn!(error = %e, "Failed to delete session secrets during clear_local_session_and_cache; SQLite cache cleared");
        }
        db_res?;
        secret_res
    }

    pub async fn fetch_active_sessions(&self) -> Result<Vec<ActiveSessionResponse>, ConnectError> {
        let sessions = self
            .with_reauth(|session| async move {
                self.api
                    .fetch_active_sessions(&session.rest_url, &session.token)
                    .await
            })
            .await?;
        let sessions_c = sessions.clone();
        let _ = self
            .with_store_blocking(move |store| store.save_cached_active_sessions(&sessions_c))
            .await;
        Ok(sessions)
    }

    pub async fn terminate_active_session(
        &self,
        target_token: Option<&str>,
    ) -> Result<(), ConnectError> {
        let target = target_token.map(str::to_string);
        let clear_others = target.is_none();
        self.with_reauth(|session| {
            let target_c = target.clone();
            async move {
                self.api
                    .delete_active_session(&session.rest_url, &session.token, target_c.as_deref())
                    .await
            }
        })
        .await?;
        if clear_others {
            let own_sid = self
                .load_saved_session()
                .ok()
                .flatten()
                .map(|s| s.session_id)
                .unwrap_or_default();
            let _ = self
                .with_store_blocking(move |store| {
                    let mut cached = store.load_cached_active_sessions()?;
                    if !own_sid.is_empty() {
                        cached.retain(|s| s.session_id == own_sid);
                    } else {
                        cached.clear();
                    }
                    store.save_cached_active_sessions(&cached)
                })
                .await;
        }
        Ok(())
    }

    /// Removes a terminated `session_id` from the offline SQLite active sessions cache.
    pub async fn prune_cached_active_session(&self, session_id: &str) -> Result<(), ConnectError> {
        let sid = session_id.trim().to_string();
        if sid.is_empty() {
            return Ok(());
        }
        self.with_store_blocking(move |store| {
            let mut cached = store.load_cached_active_sessions()?;
            let prev = cached.len();
            cached.retain(|s| s.session_id != sid);
            if cached.len() != prev {
                store.save_cached_active_sessions(&cached)?;
            }
            Ok(())
        })
        .await
    }

    pub async fn fetch_login_qr_token(
        &self,
    ) -> Result<AuthorizationQrCodeResponse, ConnectError> {
        self.with_reauth(|session| async move {
            self.api
                .fetch_login_qr_token(&session.rest_url, &session.token)
                .await
        })
        .await
    }

}

fn normalize_profile_birthday(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("0001-01-01")
        || trimmed.starts_with("0000-00-00")
    {
        String::new()
    } else {
        trimmed.to_string()
    }
}

fn apply_auth_session_to_state(auth_session: &AuthSessionResponse, session: &mut SessionState) {
    let agent = &auth_session.user.agent;
    if !agent.id.trim().is_empty() {
        session.agent_id = agent.id.trim().to_string();
        session.user_surname = agent.surname.trim().to_string();
        session.user_name = agent.name.trim().to_string();
        session.user_patronymic = agent.patronymic.trim().to_string();
        session.user_email = agent.email.trim().to_string();
        session.user_post = agent.post.trim().to_string();
        session.user_department = agent
            .department
            .as_ref()
            .map(|d| d.name.trim().to_string())
            .unwrap_or_default();
        session.user_phone = agent.phone.trim().to_string();
        session.user_birthday = normalize_profile_birthday(&agent.birthday);
        session.user_avatar_url = agent.best_avatar_url();
        session.organization_name = agent
            .counterpart
            .as_ref()
            .map(|cp| cp.display_name().to_string())
            .unwrap_or_default();
    }
    let candidate = agent.display_name();
    if !candidate.is_empty() {
        session.user_display_name = candidate;
    }
    if let Some(fs) = fs_base_url(&auth_session.servers) {
        session.fs_url = fs;
    }
    if !auth_session.session_id.trim().is_empty() {
        session.session_id = auth_session.session_id.trim().to_string();
    }
    if let Some(ws) = xmpp_ws_url(&auth_session.servers) {
        session.xmpp_url = ws;
    }
    if let Some(ref xmpp) = auth_session.servers.xmpp {
        if !xmpp.password.is_empty() {
            session.xmpp_password = xmpp.password.clone();
        }
    }
    if !agent.xmpp_domain.trim().is_empty() {
        session.xmpp_domain = agent.xmpp_domain.trim().to_string();
    }
    if agent.agent_type > 0 {
        session.agent_type = agent.agent_type;
    }
    if let Some(ref owner) = agent.counterpart_owner {
        if !owner.id.trim().is_empty() {
            session.partner_id = Some(owner.id.trim().to_string());
        }
    }
    if let Some(ref cp) = agent.counterpart {
        if !cp.id.trim().is_empty() {
            session.organization_id = Some(cp.id.trim().to_string());
        }
    }
    session.access_to_service_desk = auth_session.user.access_to_service_desk;
}

