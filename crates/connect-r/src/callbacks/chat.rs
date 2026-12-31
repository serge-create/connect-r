use app_model::AppCommand;
use slint::{ComponentHandle, SharedString};
use crate::bridge;
use super::CallbackContext;

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    let models = ctx.models;
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_select_section(move |idx| {
            c.send(AppCommand::SetActiveSection(idx));
            if idx == 0 {
                c.send(AppCommand::LoadHomeTickets {
                    filter: app_model::HomeTicketsFilter::All,
                });
            } else if idx == 3 {
                c.send(AppCommand::LoadTickets {
                    search: String::new(),
                    only_open: false,
                });
            } else if idx == 6 {
                if let Some(w) = weak.upgrade() {
                    let page = w.get_settings_page();
                    if page == 4 {
                        c.send(AppCommand::LoadActiveSessions);
                    } else if page == 5 {
                        w.invoke_storage_page_opened();
                    }
                }
            }
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_toggle_chat_notifications(move |enabled| {
            let chat_id = m_rc.borrow().active_chat_key.clone();
            if chat_id.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_chat_notifications_enabled(enabled);
            }
            c.send(AppCommand::SetConferenceNotifications { chat_id, enabled });
        });
    }
    {
        let c = controller.clone();
        ui.on_client_line_selected(move |line_id| {
            c.send(AppCommand::SelectClientLine {
                line_id: line_id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_search_changed(move |q| {
            c.send(AppCommand::SetSearchQuery(q.to_string()));
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_chat_search_changed(move |q| {
            let qs = q.to_string();
            {
                let mut m = m_rc.borrow_mut();
                m.chat_search_query = qs.clone();
                bridge::rebuild_chat_search_results(&m, &qs);
            }
            c.send(AppCommand::SetChatSearchQuery(qs));
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_tab_selected(move |t| {
            if let Some(w) = weak.upgrade() {
                w.set_active_tab(t);
            }
            let tab = match t {
                1 => app_model::ChatFilterTab::Groups,
                2 => app_model::ChatFilterTab::Colleagues,
                3 => app_model::ChatFilterTab::Other,
                _ => app_model::ChatFilterTab::All,
            };
            c.send(AppCommand::SetFilterTab(tab));
        });
    }
    {
        let c = controller.clone();
        ui.on_chat_selected(move |k| {
            c.send(AppCommand::SelectChat {
                chat_key: k.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_refresh_clicked(move || {
            c.send(AppCommand::RefreshChats);
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_load_older_clicked(move || {
            let ck = m_rc.borrow().active_chat_key.clone();
            if !ck.is_empty() {
                c.send(AppCommand::LoadOlderMessages { chat_key: ck });
            }
        });
    }
    {
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_close_active_chat(move || {
            m_rc.borrow_mut().active_chat_key.clear();
            if let Some(w) = weak.upgrade() {
                w.set_active_chat_key(SharedString::default());
            }
        });
    }
}
