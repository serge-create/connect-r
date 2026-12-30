use app_model::AppCommand;
use slint::{ComponentHandle, SharedString};
use super::CallbackContext;

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    let models = ctx.models;
    {
        let c = controller.clone();
        ui.on_ticket_filter_changed(move |search, only_open| {
            c.send(AppCommand::LoadTickets {
                search: search.to_string(),
                only_open,
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_filter_applied(move |search, status_preset, priority, channel_id, kind_id, type_id, sort_by_update| {
            let preset = match status_preset {
                1 => app_model::TicketStatusPreset::Open,
                2 => app_model::TicketStatusPreset::Closed,
                _ => app_model::TicketStatusPreset::All,
            };
            let opt = |s: SharedString| {
                let st = s.trim().to_string();
                if st.is_empty() { None } else { Some(st) }
            };
            c.send(AppCommand::LoadTicketsFiltered(app_model::TicketFilterQuery {
                search: search.to_string(),
                status_preset: preset,
                status_id: None,
                priority: opt(priority),
                channel_id: opt(channel_id),
                kind_id: opt(kind_id),
                type_id: opt(type_id),
                executor_id: None,
                is_subscribed: None,
                sort_by_update,
            }));
        });
    }
    {
        let c = controller.clone();
        ui.on_home_tickets_filter_selected(move |opt| {
            let filter = match opt.as_str() {
                "Мои заявки" => app_model::HomeTicketsFilter::My,
                "Заявки в работе" => app_model::HomeTicketsFilter::Work,
                _ => app_model::HomeTicketsFilter::All,
            };
            c.send(AppCommand::LoadHomeTickets { filter });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_ticket_download_file(move |file_id, file_name| {
            let tid = m_rc.borrow().selected_ticket_id.clone();
            if let Some(ticket_id) = tid {
                c.send(AppCommand::DownloadTicketFile {
                    ticket_id,
                    file_id: file_id.to_string(),
                    file_name: file_name.to_string(),
                });
            }
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_ticket_save_edit(move |close_after| {
            let Some(w) = weak.upgrade() else {
                return;
            };
            let Some(ticket_id) = m_rc.borrow().selected_ticket_id.clone() else {
                return;
            };
            let draft = app_model::TicketEditDraft {
                summary: w.get_ticket_title().to_string(),
                description: w.get_ticket_description().to_string(),
                result: w.get_ticket_result().to_string(),
                status_id: w.get_ticket_status_id().to_string(),
                executor_id: w.get_ticket_executor_id().to_string(),
                priority: w.get_ticket_priority_code().to_string(),
                kind_id: w.get_ticket_kind_id().to_string(),
                type_id: w.get_ticket_type_id().to_string(),
                channel_id: w.get_ticket_channel_id().to_string(),
                deadline: w.get_ticket_deadline().to_string(),
                duration_hhmm: w.get_ticket_duration_hhmm().to_string(),
            };
            c.send(AppCommand::SaveTicketEdit {
                ticket_id,
                draft,
                close_after,
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_ticket_set_shadowing(move |is_subscribed, sub_type| {
            if let Some(ticket_id) = m_rc.borrow().selected_ticket_id.clone() {
                c.send(AppCommand::SetTicketShadowing {
                    ticket_id,
                    is_subscribed,
                    subscription_type: sub_type.to_string(),
                });
            }
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_ticket_open_client_chat(move || {
            if let Some(w) = weak.upgrade() {
                w.set_ticket_detail_open(false);
            }
            if let Some(ticket_id) = m_rc.borrow().selected_ticket_id.clone() {
                c.send(AppCommand::OpenTicketClientChat { ticket_id });
            }
        });
    }
    {
        let c = controller.clone();
        let c2 = controller.clone();
        ui.on_ticket_selected(move |id| {
            c2.send(AppCommand::SelectTicket {
                ticket_id: id.to_string(),
            });
        });
        let c_edit = controller.clone();
        let m_edit = models.clone();
        ui.on_ticket_edit_message(move |mid, txt| {
            if let Some(tid) = m_edit.borrow().selected_ticket_id.clone() {
                c_edit.send(AppCommand::EditTicketMessage {
                    ticket_id: tid,
                    message_id: mid.to_string(),
                    new_text: txt.to_string(),
                });
            }
        });
        let c_del = controller.clone();
        let m_del = models.clone();
        ui.on_ticket_delete_message(move |mid| {
            if let Some(tid) = m_del.borrow().selected_ticket_id.clone() {
                c_del.send(AppCommand::DeleteTicketMessage {
                    ticket_id: tid,
                    message_id: mid.to_string(),
                });
            }
        });
        let m_reply = models.clone();
        ui.on_ticket_send_reply(move |txt| {
            if let Some(tid) = m_reply.borrow().selected_ticket_id.clone() {
                if !tid.is_empty() {
                    c.send(AppCommand::SendTicketMessage {
                        ticket_id: tid,
                        text: txt.to_string(),
                    });
                }
            }
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_open_create(move || {
            c.send(AppCommand::OpenCreateTicketForm {
                line_id: None,
                initiator_id: None,
                initiator_name: None,
                description: None,
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_create_from_chat(move || {
            c.send(AppCommand::OpenCreateTicketFromMessage { message_id: None });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_create_from_message(move |msg_id| {
            let mid = msg_id.trim().to_string();
            c.send(AppCommand::OpenCreateTicketFromMessage {
                message_id: if mid.is_empty() { None } else { Some(mid) },
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_create_line_selected(move |line_id| {
            c.send(AppCommand::SelectCreateTicketLine {
                line_id: line_id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_create_kind_selected(move |kind_id| {
            c.send(AppCommand::SelectCreateTicketKind {
                kind_id: kind_id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_ticket_create_search_clients(move |line_id, query| {
            c.send(AppCommand::SearchTicketClients {
                line_id: line_id.to_string(),
                query: query.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_ticket_create_submitted(move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            let draft = app_model::TicketCreateDraft {
                line_id: w.get_ticket_create_line_id().to_string(),
                initiator_id: w.get_ticket_create_initiator_id().to_string(),
                executor_id: w.get_ticket_create_executor_id().to_string(),
                kind_id: w.get_ticket_create_kind_id().to_string(),
                type_id: w.get_ticket_create_type_id().to_string(),
                channel_id: w.get_ticket_create_channel_id().to_string(),
                status_id: w.get_ticket_create_status_id().to_string(),
                priority: w.get_ticket_create_priority_code().to_string(),
                summary: w.get_ticket_create_summary().to_string(),
                description: w.get_ticket_create_description().to_string(),
                result: w.get_ticket_create_result().to_string(),
                duration_hhmm: w.get_ticket_create_duration_hhmm().to_string(),
                deadline: w.get_ticket_create_deadline().to_string(),
            };
            c.send(AppCommand::CreateTicket { draft });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_ticket_attach_file(move || {
            let Some(ticket_id) = m_rc.borrow().selected_ticket_id.clone() else {
                return;
            };
            let c2 = c.clone();
            std::thread::spawn(move || {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Прикрепить файл к заявке")
                    .pick_file()
                {
                    c2.send(AppCommand::UploadTicketFile { ticket_id, path });
                }
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_ticket_delete_file(move |file_id| {
            if let Some(ticket_id) = m_rc.borrow().selected_ticket_id.clone() {
                c.send(AppCommand::DeleteTicketFile {
                    ticket_id,
                    file_id: file_id.to_string(),
                });
            }
        });
    }
}
