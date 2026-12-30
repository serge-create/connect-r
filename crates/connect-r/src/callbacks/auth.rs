use app_model::AppCommand;
use slint::ComponentHandle;
use crate::bridge;
use super::CallbackContext;

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    {
        let c = controller.clone();
        ui.on_login_submitted(move |url, user, pass, remember| {
            c.send(AppCommand::Login {
                server_url: url.to_string(),
                login: user.to_string(),
                password: pass.to_string(),
                remember_me: remember,
            });
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_login_from_original(move || {
            let server_url = weak
                .upgrade()
                .map(|w| w.get_login_server_url().to_string())
                .unwrap_or_else(|| connect_core::DEFAULT_ROUTER_URL.to_string());
            c.send(AppCommand::LoginFromOriginalConnect { server_url });
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_set_own_presence(move |code| {
            if let Some(w) = weak.upgrade() {
                w.set_own_presence_kind(code);
            }
            c.send(AppCommand::SetOwnPresence {
                presence: bridge::code_to_presence(code),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_logout_clicked(move || {
            c.send(AppCommand::Logout);
        });
    }
}
