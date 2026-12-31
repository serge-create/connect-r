use app_model::state::ComposerMode;
use app_model::{AppCommand, AppController, AppEvent, HostCheckStatus};
use slint::{ComponentHandle, Image, Model, SharedString, Weak};

use crate::{
    ClientLineData, DeviceItemData, HostCheckRow, MainWindow, TicketItemData, TicketOptionData,
};

use super::helpers::{
    fit_preview_size, presence_to_code, rgba_frame_to_slint_image, scroll_and_highlight_message,
    short_display_name, show_transient_toast, split_full_name,
};
use super::models::{
    apply_ticket_detail, chat_to_data, message_to_data, populate_static_demo_panels,
    rebuild_chat_search_results, rebuild_picker_items, ticket_to_data, UiModels,
};

pub fn apply_event(
    ui: &MainWindow,
    models: &mut UiModels,
    ctrl: &AppController,
    ev: AppEvent,
) {
    match ev {
        AppEvent::SessionReady {
            user_name,
            login,
            agent_id,
            server_url,
            own_presence,
            access_tickets,
            profile,
            xmpp_connected,
        } => {
            models.own_agent_id = agent_id;
            ui.set_screen(1);
            ui.set_login_server_url(SharedString::from(server_url));
            ui.set_login_error(SharedString::default());
            let effective_name = if !profile.display_name.trim().is_empty() {
                profile.display_name.as_str()
            } else {
                user_name.as_str()
            };
            let effective_login = if !profile.login.trim().is_empty() {
                profile.login.as_str()
            } else {
                login.as_str()
            };
            ui.set_user_name(SharedString::from(effective_name));
            ui.set_user_login(SharedString::from(effective_login));
            let (surname, first_name, patronymic) = if !profile.surname.trim().is_empty()
                || !profile.name.trim().is_empty()
                || !profile.patronymic.trim().is_empty()
            {
                (
                    profile.surname.clone(),
                    profile.name.clone(),
                    profile.patronymic.clone(),
                )
            } else {
                split_full_name(effective_name)
            };
            ui.set_user_surname(SharedString::from(surname));
            ui.set_user_first_name(SharedString::from(first_name));
            ui.set_user_patronymic(SharedString::from(patronymic));
            ui.set_user_email(SharedString::from(profile.email.as_str()));
            ui.set_user_post(SharedString::from(profile.post.as_str()));
            ui.set_user_dept(SharedString::from(profile.department.as_str()));
            ui.set_user_phone(SharedString::from(profile.phone.as_str()));
            ui.set_user_birthday(SharedString::from(profile.birthday.as_str()));
            ui.set_user_org(SharedString::from(profile.organization_name.as_str()));
            ui.set_user_letter(SharedString::from(app_model::format::avatar_letter(
                effective_name,
            )));
            ui.set_user_color_idx(app_model::format::color_index_for_name(effective_name));
            ui.set_own_presence_kind(presence_to_code(own_presence));
            ui.set_xmpp_connected(xmpp_connected);
            ui.set_show_tickets(access_tickets);
            models.own_avatar_url = profile.avatar_url.clone();
            if let Some(ref av_url) = profile.avatar_url {
                if let Some(img) = models.avatars.get(av_url) {
                    ui.set_user_has_avatar(true);
                    ui.set_user_avatar(img.clone());
                } else {
                    ui.set_user_has_avatar(false);
                    ui.set_user_avatar(Image::default());
                }
            } else {
                ui.set_user_has_avatar(false);
                ui.set_user_avatar(Image::default());
            }
            let short = short_display_name(effective_name);
            let title = if short.is_empty() {
                "Коннект-Р".to_string()
            } else {
                format!("Коннект-Р — {short}")
            };
            ui.set_window_title(SharedString::from(title));
            if models.demo_mode {
                populate_static_demo_panels(models);
            } else {
                models.side_members.set_vec(Vec::new());
                models.side_files.set_vec(Vec::new());
                models.side_common_groups.set_vec(Vec::new());
                models.mentions.set_vec(Vec::new());
                models.devices.set_vec(Vec::new());
            }
        }
        AppEvent::RequireLogin {
            server_url,
            message,
            original_login,
            original_running,
        } => {
            ui.set_screen(0);
            ui.set_window_title(SharedString::from("Коннект-Р"));
            ui.set_login_server_url(SharedString::from(server_url));
            ui.set_login_busy(false);
            ui.set_login_error(SharedString::from(message.unwrap_or_default()));
            ui.set_login_original_user(SharedString::from(original_login.unwrap_or_default()));
            ui.set_login_original_running(original_running);
            ui.set_user_name(SharedString::default());
            ui.set_user_login(SharedString::default());
            ui.set_user_surname(SharedString::default());
            ui.set_user_first_name(SharedString::default());
            ui.set_user_patronymic(SharedString::default());
            ui.set_user_email(SharedString::default());
            ui.set_user_post(SharedString::default());
            ui.set_user_dept(SharedString::default());
            ui.set_user_phone(SharedString::default());
            ui.set_user_birthday(SharedString::default());
            ui.set_user_org(SharedString::default());
            ui.set_user_letter(SharedString::default());
            ui.set_user_has_avatar(false);
            ui.set_user_avatar(Image::default());
            ui.set_xmpp_connected(false);
            models.clear_for_logout();
            ui.set_selected_client_line_name(SharedString::default());
            ui.set_active_chat_key(SharedString::default());
            ui.set_chat_title(SharedString::default());
            ui.set_chat_subtitle(SharedString::default());
            ui.set_chat_avatar_letter(SharedString::default());
            ui.set_chat_avatar_color_idx(0);
            ui.set_chat_has_avatar(false);
            ui.set_chat_avatar(Image::default());
            ui.set_chat_presence_kind(0);
            ui.set_chat_typing(SharedString::default());
            ui.set_chat_search_text(SharedString::default());
            ui.set_chat_is_group(false);
            ui.set_chat_is_client(false);
            ui.set_chat_notifications_enabled(true);
            ui.set_composer_text(SharedString::default());
            ui.set_composer_mode_title(SharedString::default());
            ui.set_composer_mode_preview(SharedString::default());
            ui.set_is_forward_mode(false);
            ui.set_pinned_message_id(SharedString::default());
            ui.set_pinned_preview(SharedString::default());
            ui.set_pinned_count(0);
            ui.set_total_unread(0);
            ui.set_contacts_unread(0);
            ui.set_lines_unread(0);
            ui.set_clients_unread(0);
            ui.set_tickets_unread(0);
            ui.set_show_tickets(false);
            ui.set_upload_progress(-1);
            ui.set_upload_label(SharedString::default());
            ui.set_has_provided_lines(false);
            ui.set_devices_from_cache(false);
            ui.set_settings_search_text(SharedString::default());
            ui.set_settings_search_state(crate::callbacks::settings::search_match_to_slint(
                &crate::settings::SettingsSearchMatch::default(),
            ));
            ui.set_selection_mode(false);
            ui.set_selected_count(0);
            ui.set_picker_selected_count(0);
            ui.set_ticket_detail_open(false);
            ui.set_ticket_create_open(false);
            ui.set_ticket_number(SharedString::default());
            ui.set_ticket_created(SharedString::default());
            ui.set_ticket_title(SharedString::default());
            ui.set_ticket_status_id(SharedString::default());
            ui.set_ticket_status(SharedString::default());
            ui.set_ticket_status_kind(0);
            ui.set_ticket_priority_code(SharedString::default());
            ui.set_ticket_priority(SharedString::default());
            ui.set_ticket_client(SharedString::default());
            ui.set_ticket_line(SharedString::default());
            ui.set_ticket_author(SharedString::default());
            ui.set_ticket_executor_id(SharedString::default());
            ui.set_ticket_executor(SharedString::default());
            ui.set_ticket_channel_id(SharedString::default());
            ui.set_ticket_channel(SharedString::default());
            ui.set_ticket_type_id(SharedString::default());
            ui.set_ticket_type(SharedString::default());
            ui.set_ticket_kind_id(SharedString::default());
            ui.set_ticket_kind(SharedString::default());
            ui.set_ticket_duration_hhmm(SharedString::default());
            ui.set_ticket_deadline(SharedString::default());
            ui.set_ticket_description(SharedString::default());
            ui.set_ticket_result(SharedString::default());
            ui.set_ticket_is_subscribed(false);
            ui.set_ticket_subscription_label(SharedString::default());
            ui.set_ticket_upload_progress(-1);
            ui.set_ticket_upload_label(SharedString::default());
            ui.set_ticket_create_line_id(SharedString::default());
            ui.set_ticket_create_line_name(SharedString::default());
            ui.set_ticket_create_initiator_id(SharedString::default());
            ui.set_ticket_create_initiator_name(SharedString::default());
            ui.set_ticket_create_executor_id(SharedString::default());
            ui.set_ticket_create_executor_name(SharedString::default());
            ui.set_ticket_create_kind_id(SharedString::default());
            ui.set_ticket_create_kind_name(SharedString::default());
            ui.set_ticket_create_type_id(SharedString::default());
            ui.set_ticket_create_type_name(SharedString::default());
            ui.set_ticket_create_channel_id(SharedString::default());
            ui.set_ticket_create_channel_name(SharedString::default());
            ui.set_ticket_create_status_id(SharedString::default());
            ui.set_ticket_create_status_name(SharedString::default());
            ui.set_ticket_create_priority_code(SharedString::default());
            ui.set_ticket_create_priority_label(SharedString::default());
            ui.set_ticket_create_summary(SharedString::default());
            ui.set_ticket_create_description(SharedString::default());
            ui.set_ticket_create_result(SharedString::default());
            ui.set_ticket_create_duration_hhmm(SharedString::default());
            ui.set_ticket_create_deadline(SharedString::default());
            ui.set_ticket_create_validation_error(SharedString::default());
            ui.set_ticket_create_submitting(false);
            ui.set_side_panel_open(false);
            ui.set_chat_search_open(false);
            ui.set_create_group_open(false);
            ui.set_forward_picker_open(false);
            ui.set_logout_dialog_open(false);
            ui.set_device_confirm_open(false);
            ui.set_qr_dialog_open(false);
            ui.set_check_hosts_open(false);
            ui.set_host_check_running(false);
            ui.set_host_check_has_log(false);
            ui.set_viewer_open(false);
            ui.set_viewer_loading(false);
            ui.set_viewer_title(SharedString::default());
            ui.set_viewer_image(Image::default());
            ui.set_viewer_zoom(1.0);
            ui.set_current_device_name(SharedString::default());
            ui.set_current_device_subtitle(SharedString::default());
            ui.set_devices_loading(false);
            ui.set_devices_error(SharedString::default());
            ui.set_qr_loading(false);
            ui.set_qr_has_image(false);
            ui.set_qr_image(Image::default());
            ui.set_qr_error(SharedString::default());
            ui.set_qr_ttl_label(SharedString::default());
            crate::platform::update_taskbar_unread_badge(0);
        }
        AppEvent::LoginBusy(busy) => {
            ui.set_login_busy(busy);
        }
        AppEvent::LoginFailed { message } => {
            ui.set_login_error(SharedString::from(message));
        }
        AppEvent::ConnectionChanged(conn) => {
            ui.set_xmpp_connected(conn.is_xmpp_connected());
            ui.set_connection_banner(SharedString::from(conn.label_ru()));
            ui.set_connection_warning(conn.is_quiet_warning());
        }
        AppEvent::OwnPresenceChanged(kind) => {
            ui.set_own_presence_kind(presence_to_code(kind));
        }
        AppEvent::HostDiagnosticsUpdated {
            checking,
            items,
            log_text,
        } => {
            let rows: Vec<HostCheckRow> = items
                .into_iter()
                .map(|it| {
                    let (status_code, status_text) = match it.status {
                        HostCheckStatus::Checking => (0, "Проверка…".to_string()),
                        HostCheckStatus::Available => {
                            let label = match it.latency_ms {
                                Some(ms) => format!("Доступен ({ms} мс)"),
                                None => "Доступен".to_string(),
                            };
                            (1, label)
                        }
                        HostCheckStatus::Unavailable => (2, "Недоступен".to_string()),
                    };
                    HostCheckRow {
                        label: SharedString::from(it.label),
                        host_port: SharedString::from(format!("{}:{}", it.host, it.port)),
                        protocol: SharedString::from(it.protocol.to_ascii_uppercase()),
                        status_code,
                        status_text: SharedString::from(status_text),
                        detail: SharedString::from(it.detail),
                    }
                })
                .collect();
            models.host_checks.set_vec(rows);
            models.last_diagnostics_log = log_text;
            ui.set_host_check_running(checking);
            ui.set_host_check_has_log(!models.last_diagnostics_log.trim().is_empty());
        }
        AppEvent::ActiveSessionsUpdated {
            loading,
            current,
            others,
            error,
            from_cache,
        } => {
            ui.set_devices_loading(loading);
            ui.set_devices_from_cache(from_cache);
            ui.set_devices_error(SharedString::from(error.unwrap_or_default()));
            if let Some(cur) = current {
                ui.set_current_device_name(SharedString::from(cur.device_name));
                ui.set_current_device_subtitle(SharedString::from(cur.subtitle));
            }
            let rows: Vec<DeviceItemData> = others
                .into_iter()
                .map(|d| DeviceItemData {
                    token: SharedString::from(d.token),
                    name: SharedString::from(d.device_name),
                    subtitle: SharedString::from(d.subtitle),
                    online: d.is_online,
                    current: d.is_current,
                })
                .collect();
            models.devices.set_vec(rows);
        }
        AppEvent::LoginQrUpdated {
            loading,
            payload,
            expired_at_ms,
            error,
        } => {
            if ui.get_qr_is_download_mode() {
                return;
            }
            ui.set_qr_loading(loading);
            models.qr_expired_at_ms = expired_at_ms;
            if let Some(err) = error {
                ui.set_qr_error(SharedString::from(err));
                ui.set_qr_has_image(false);
                ui.set_qr_ttl_label(SharedString::default());
            } else if let Some(ref p) = payload {
                if let Some(frame) = app_model::render_qr_rgba(p, 220) {
                    ui.set_qr_image(rgba_frame_to_slint_image(&frame));
                    ui.set_qr_has_image(true);
                    ui.set_qr_error(SharedString::default());
                    ui.set_qr_ttl_label(SharedString::from(format_qr_ttl_label(expired_at_ms)));
                } else {
                    ui.set_qr_has_image(false);
                    ui.set_qr_error(SharedString::from("Не удалось сформировать QR-код"));
                    ui.set_qr_ttl_label(SharedString::default());
                }
            } else if loading {
                ui.set_qr_error(SharedString::default());
            }
        }
        AppEvent::ChatsReplaced {
            chats,
            total_unread,
        } => {
            models.raw_chats = chats.clone();
            models.chat_index.clear();
            models.chat_avatar_urls.clear();
            let searching = !ui.get_search_text().is_empty();
            let old_len = models.chats.row_count();
            for (i, c) in chats.iter().enumerate() {
                models.chat_index.insert(c.chat_key.clone(), i);
                if let Some(ref url) = c.avatar_url {
                    models
                        .chat_avatar_urls
                        .insert(c.chat_key.clone(), url.clone());
                    if !models.avatars.contains_key(url) {
                        ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                    }
                }
                let header = if searching && i == 0 {
                    "Моя компания"
                } else {
                    ""
                };
                let row = chat_to_data(c, &models.avatars, header, models.birthday_notify_days);
                if i < old_len {
                    models.chats.set_row_data(i, row);
                } else {
                    models.chats.push(row);
                }
            }
            while models.chats.row_count() > chats.len() {
                models.chats.remove(models.chats.row_count() - 1);
            }
            rebuild_picker_items(models);
            ui.set_total_unread(total_unread);
            crate::platform::update_taskbar_unread_badge(total_unread);
        }
        AppEvent::ClientLinesUpdated {
            lines,
            selected_line_name,
            has_provided_lines,
        } => {
            ui.set_has_provided_lines(has_provided_lines);
            models.client_line_avatar_urls.clear();
            let rows: Vec<ClientLineData> = lines
                .into_iter()
                .map(|ln| {
                    let (has_avatar, avatar) = if let Some(ref url) = ln.avatar_url {
                        models
                            .client_line_avatar_urls
                            .insert(ln.id.clone(), url.clone());
                        if let Some(img) = models.avatars.get(url) {
                            (true, img.clone())
                        } else {
                            ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                            (false, Image::default())
                        }
                    } else {
                        (false, Image::default())
                    };
                    ClientLineData {
                        id: SharedString::from(ln.id),
                        name: SharedString::from(ln.name),
                        letter: SharedString::from(ln.avatar_letter),
                        color_idx: ln.avatar_color_idx,
                        has_avatar,
                        avatar,
                        unread_count: ln.unread_count,
                        active: ln.active,
                    }
                })
                .collect();
            models.client_lines.set_vec(rows);
            ui.set_selected_client_line_name(SharedString::from(selected_line_name));
        }
        AppEvent::ChatUpdated { chat, total_unread } => {
            let row_data = chat_to_data(&chat, &models.avatars, "", models.birthday_notify_days);
            if let Some(existing) = models
                .raw_chats
                .iter_mut()
                .find(|c| c.chat_key == chat.chat_key)
            {
                *existing = chat.clone();
            } else {
                models.raw_chats.push(chat.clone());
            }
            if let Some(&idx) = models.chat_index.get(&chat.chat_key) {
                models.chats.set_row_data(idx, row_data);
            } else {
                let idx = models.chats.row_count();
                models.chat_index.insert(chat.chat_key.clone(), idx);
                models.chats.push(row_data);
            }
            if let Some(ref url) = chat.avatar_url {
                models
                    .chat_avatar_urls
                    .insert(chat.chat_key.clone(), url.clone());
                if !models.avatars.contains_key(url) {
                    ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                }
            }
            ui.set_total_unread(total_unread);
            crate::platform::update_taskbar_unread_badge(total_unread);
        }
        AppEvent::ActiveChatHeader {
            chat_key,
            title,
            subtitle,
            avatar_url,
            avatar_letter,
            avatar_color_idx,
            is_group,
            notifications_enabled,
            presence,
            typing_text,
        } => {
            if models.active_chat_key != chat_key {
                models.chat_search_query.clear();
                models.selected_msg_ids.clear();
                ui.set_selection_mode(false);
                ui.set_selected_count(0);
                ui.set_chat_search_text(SharedString::default());
                ui.set_chat_search_open(false);
                models.chat_search_results.set_vec(Vec::new());
            }
            models.active_chat_key = chat_key.clone();
            models.active_chat_avatar_url = avatar_url.clone();
            let is_client_chat = chat_key.starts_with("line:")
                || chat_key.starts_with("line_prov:")
                || chat_key.starts_with("line_rec:")
                || chat_key.starts_with("line_recv:");
            ui.set_active_chat_key(SharedString::from(chat_key));
            ui.set_chat_title(SharedString::from(title));
            ui.set_chat_subtitle(SharedString::from(subtitle));
            ui.set_chat_avatar_letter(SharedString::from(avatar_letter));
            ui.set_chat_avatar_color_idx(avatar_color_idx);
            ui.set_chat_is_group(is_group);
            ui.set_chat_is_client(is_client_chat);
            ui.set_chat_notifications_enabled(notifications_enabled);
            ui.set_chat_presence_kind(presence_to_code(presence));
            ui.set_chat_typing(SharedString::from(typing_text));
            if let Some(ref url) = avatar_url {
                if let Some(img) = models.avatars.get(url) {
                    ui.set_chat_has_avatar(true);
                    ui.set_chat_avatar(img.clone());
                } else {
                    ui.set_chat_has_avatar(false);
                    ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                }
            } else {
                ui.set_chat_has_avatar(false);
            }
        }
        AppEvent::MessagesReplaced {
            chat_key,
            items,
            has_more,
        } => {
            if models.active_chat_key != chat_key {
                return;
            }
            let was_empty = models.messages.row_count() == 0;
            let was_at_bottom = was_empty || ui.invoke_is_at_bottom();
            let old_len = models.messages.row_count();
            models.msg_index.clear();
            models.msg_avatar_urls.clear();
            for (i, m) in items.iter().enumerate() {
                models.msg_index.insert(m.id.clone(), i);
                if let Some(ref url) = m.author_avatar_url {
                    models.msg_avatar_urls.insert(m.id.clone(), url.clone());
                    if !models.avatars.contains_key(url) {
                        ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                    }
                }
                let row = message_to_data(
                    m,
                    &models.avatars,
                    &models.previews,
                    &models.preview_sizes,
                    &models.chat_search_query,
                    &models.selected_msg_ids,
                );
                if i < old_len {
                    models.messages.set_row_data(i, row);
                } else {
                    models.messages.push(row);
                }
            }
            while models.messages.row_count() > items.len() {
                models.messages.remove(models.messages.row_count() - 1);
            }
            ui.set_has_more_history(has_more);
            if !models.chat_search_query.is_empty() {
                rebuild_chat_search_results(models, &models.chat_search_query);
            }
            let pending_target = models
                .pending_scroll_msg
                .as_ref()
                .filter(|(ck, _)| ck == &chat_key)
                .and_then(|(_, mid)| models.msg_index.get(mid).map(|&idx| (idx, mid.clone())));
            if let Some((row_idx, mid)) = pending_target {
                models.pending_scroll_msg = None;
                scroll_and_highlight_message(ui, row_idx, mid);
            } else if was_at_bottom {
                let ui_weak: Weak<MainWindow> = ui.as_weak();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ui_weak.upgrade() {
                        w.invoke_scroll_to_bottom();
                    }
                });
            }
        }
        AppEvent::MessagesPrepended {
            chat_key,
            items,
            added_count,
            has_more,
        } => {
            if models.active_chat_key != chat_key {
                return;
            }
            let old_height = ui.invoke_current_viewport_height();
            models.pending_prepend_height = Some(old_height);
            models.msg_index.clear();
            models.msg_avatar_urls.clear();
            let mut rows = Vec::with_capacity(items.len());
            for (i, m) in items.iter().enumerate() {
                models.msg_index.insert(m.id.clone(), i);
                if let Some(ref url) = m.author_avatar_url {
                    models.msg_avatar_urls.insert(m.id.clone(), url.clone());
                    if !models.avatars.contains_key(url) {
                        ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                    }
                }
                rows.push(message_to_data(
                    m,
                    &models.avatars,
                    &models.previews,
                    &models.preview_sizes,
                    &models.chat_search_query,
                    &models.selected_msg_ids,
                ));
            }
            models.messages.set_vec(rows);
            ui.set_has_more_history(has_more);
            if added_count > 0 {
                let ui_weak: Weak<MainWindow> = ui.as_weak();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ui_weak.upgrade() {
                        w.invoke_preserve_scroll_after_prepend(old_height);
                    }
                });
            }
        }
        AppEvent::MessageUpserted { chat_key, item } => {
            if models.active_chat_key != chat_key {
                return;
            }
            if let Some(ref url) = item.author_avatar_url {
                models.msg_avatar_urls.insert(item.id.clone(), url.clone());
                if !models.avatars.contains_key(url) {
                    ctrl.send(AppCommand::RequestAvatar { url: url.clone() });
                }
            }
            let data = message_to_data(
                &item,
                &models.avatars,
                &models.previews,
                &models.preview_sizes,
                &models.chat_search_query,
                &models.selected_msg_ids,
            );
            let was_at_bottom = ui.invoke_is_at_bottom();
            if let Some(&idx) = models.msg_index.get(&item.id) {
                models.messages.set_row_data(idx, data);
            } else {
                let idx = models.messages.row_count();
                models.msg_index.insert(item.id.clone(), idx);
                models.messages.push(data);
                if was_at_bottom {
                    let ui_weak: Weak<MainWindow> = ui.as_weak();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = ui_weak.upgrade() {
                            w.invoke_scroll_to_bottom();
                        }
                    });
                }
            }
        }
        AppEvent::MessageRemoved {
            chat_key,
            message_id,
        } => {
            if models.active_chat_key != chat_key {
                return;
            }
            if let Some(idx) = models.msg_index.remove(&message_id) {
                if idx < models.messages.row_count() {
                    models.messages.remove(idx);
                    models.msg_index.clear();
                    for i in 0..models.messages.row_count() {
                        if let Some(row) = models.messages.row_data(i) {
                            models.msg_index.insert(row.id.to_string(), i);
                        }
                    }
                }
            }
        }
        AppEvent::PinnedMessagesUpdated {
            chat_key,
            message_id,
            preview,
            count,
        } => {
            if models.active_chat_key == chat_key {
                ui.set_pinned_message_id(SharedString::from(message_id));
                ui.set_pinned_preview(SharedString::from(preview));
                ui.set_pinned_count(count as i32);
            }
        }
        AppEvent::NavigateToChat {
            section,
            chat_key,
            message_id,
        } => {
            if ui.get_active_section() != section {
                ui.set_active_section(section);
            }
            if let Some(mid) = message_id {
                if models.active_chat_key == chat_key {
                    if let Some(&idx) = models.msg_index.get(&mid) {
                        models.pending_scroll_msg = None;
                        scroll_and_highlight_message(ui, idx, mid);
                    } else {
                        models.pending_scroll_msg = Some((chat_key, mid));
                    }
                } else {
                    models.pending_scroll_msg = Some((chat_key, mid));
                }
            } else {
                models.pending_scroll_msg = None;
            }
        }
        AppEvent::ComposerModeChanged(mode) => match mode {
            ComposerMode::Normal => {
                ui.set_composer_mode_title(SharedString::default());
                ui.set_composer_mode_preview(SharedString::default());
                ui.set_is_forward_mode(false);
            }
            ComposerMode::Forward {
                author, preview, ..
            } => {
                ui.set_composer_mode_title(SharedString::from(format!("Переслано от {author}")));
                ui.set_composer_mode_preview(SharedString::from(preview));
                ui.set_is_forward_mode(true);
            }
            ComposerMode::Reply {
                author, preview, ..
            } => {
                ui.set_composer_mode_title(SharedString::from(format!("Ответ: {author}")));
                ui.set_composer_mode_preview(SharedString::from(preview));
                ui.set_is_forward_mode(false);
            }
            ComposerMode::Edit { original_text, .. } => {
                ui.set_composer_mode_title(SharedString::from("Редактирование сообщения"));
                ui.set_composer_mode_preview(SharedString::from(original_text.as_str()));
                ui.set_composer_text(SharedString::from(original_text));
                ui.set_is_forward_mode(false);
            }
        },
        AppEvent::TypingChanged {
            chat_key,
            typing_text,
        } => {
            if models.active_chat_key == chat_key {
                ui.set_chat_typing(SharedString::from(typing_text));
            }
        }
        AppEvent::PresenceChanged {
            chat_key,
            presence,
            is_mobile,
            subtitle,
        } => {
            if let Some(&idx) = models.chat_index.get(&chat_key) {
                if let Some(mut row) = models.chats.row_data(idx) {
                    row.presence_kind = presence_to_code(presence);
                    row.is_mobile = is_mobile;
                    models.chats.set_row_data(idx, row);
                }
            }
            if models.active_chat_key == chat_key {
                ui.set_chat_presence_kind(presence_to_code(presence));
                ui.set_chat_subtitle(SharedString::from(subtitle));
            }
        }
        AppEvent::AvatarReady { url, frame } => {
            let img = rgba_frame_to_slint_image(&frame);
            models.insert_avatar(url.clone(), img.clone());
            for (ck, av_url) in &models.chat_avatar_urls {
                if av_url == &url {
                    if let Some(&idx) = models.chat_index.get(ck) {
                        if let Some(mut row) = models.chats.row_data(idx) {
                            row.has_avatar = true;
                            row.avatar = img.clone();
                            models.chats.set_row_data(idx, row);
                        }
                    }
                }
            }
            if models.active_chat_avatar_url.as_deref() == Some(url.as_str()) {
                ui.set_chat_has_avatar(true);
                ui.set_chat_avatar(img.clone());
            }
            for idx in 0..models.client_lines.row_count() {
                if let Some(mut row) = models.client_lines.row_data(idx) {
                    if models
                        .client_line_avatar_urls
                        .get(row.id.as_str())
                        .map(String::as_str)
                        == Some(url.as_str())
                    {
                        row.has_avatar = true;
                        row.avatar = img.clone();
                        models.client_lines.set_row_data(idx, row);
                    }
                }
            }
            for (mid, av_url) in &models.msg_avatar_urls {
                if av_url == &url {
                    if let Some(&idx) = models.msg_index.get(mid) {
                        if let Some(mut row) = models.messages.row_data(idx) {
                            row.has_author_avatar = true;
                            row.author_avatar = img.clone();
                            models.messages.set_row_data(idx, row);
                        }
                    }
                }
            }
        }
        AppEvent::OwnAvatarReady { url, frame } => {
            if models.own_avatar_url.as_deref() == Some(url.as_str()) {
                let img = rgba_frame_to_slint_image(&frame);
                models.insert_avatar(url, img.clone());
                ui.set_user_has_avatar(true);
                ui.set_user_avatar(img);
            }
        }
        AppEvent::PreviewReady { message_id, frame } => {
            let (pw, ph) = fit_preview_size(frame.width, frame.height, 320.0, 240.0);
            let img = rgba_frame_to_slint_image(&frame);
            models.insert_preview(message_id.clone(), img.clone(), (pw, ph));
            if let Some(&idx) = models.msg_index.get(&message_id) {
                if let Some(mut row) = models.messages.row_data(idx) {
                    row.has_preview = true;
                    row.preview_image = img;
                    row.preview_width = pw;
                    row.preview_height = ph;
                    models.messages.set_row_data(idx, row);
                }
            }
        }
        AppEvent::FullImageReady {
            message_id,
            file_name,
            frame,
        } => {
            if models.viewer_message_id.as_deref() == Some(message_id.as_str())
                && ui.get_viewer_open()
            {
                let img = rgba_frame_to_slint_image(&frame);
                models.viewer_last_frame = Some((file_name.clone(), frame));
                ui.set_viewer_title(SharedString::from(file_name));
                ui.set_viewer_image(img);
                ui.set_viewer_loading(false);
            }
        }
        AppEvent::TransferProgress {
            chat_key,
            message_id,
            percent,
            ..
        } => {
            if models.active_chat_key == chat_key {
                if let Some(&idx) = models.msg_index.get(&message_id) {
                    if let Some(mut row) = models.messages.row_data(idx) {
                        row.download_progress = percent;
                        models.messages.set_row_data(idx, row);
                    }
                }
            }
        }
        AppEvent::FileDownloadedState {
            chat_key,
            message_id,
            downloaded,
        } => {
            if models.active_chat_key == chat_key {
                if let Some(&idx) = models.msg_index.get(&message_id) {
                    if let Some(mut row) = models.messages.row_data(idx) {
                        row.file_downloaded = downloaded;
                        models.messages.set_row_data(idx, row);
                    }
                }
            }
        }
        AppEvent::UploadProgress { percent, label } => {
            ui.set_upload_progress(percent);
            ui.set_upload_label(SharedString::from(label));
        }
        AppEvent::AudioStateChanged {
            message_id,
            playing,
            paused,
        } => {
            if let Some(&idx) = models.msg_index.get(&message_id) {
                if let Some(mut row) = models.messages.row_data(idx) {
                    row.is_audio_playing = playing;
                    row.is_audio_paused = paused;
                    models.messages.set_row_data(idx, row);
                }
            }
        }
        AppEvent::IncomingNotification {
            title,
            body,
            chat_key,
        } => {
            crate::platform::show_toast(&title, &body, &chat_key);
            crate::platform::play_notification_chime();
        }
        AppEvent::UnreadTotalChanged(total) => {
            ui.set_total_unread(total);
            crate::platform::update_taskbar_unread_badge(total);
        }
        AppEvent::UnreadCountersChanged(c) => {
            ui.set_total_unread(c.total);
            ui.set_contacts_unread(c.contacts);
            ui.set_lines_unread(c.lines);
            ui.set_clients_unread(c.clients);
            ui.set_tickets_unread(c.tickets);
            crate::platform::update_taskbar_unread_badge(c.total);
        }
        AppEvent::ErrorToast(msg) => {
            show_transient_toast(ui.as_weak(), msg, true);
        }
        AppEvent::InfoToast(msg) => {
            show_transient_toast(ui.as_weak(), msg, false);
        }
        AppEvent::TicketsUpdated(list) => {
            let selected = models.selected_ticket_id.as_deref();
            let rows: Vec<TicketItemData> =
                list.iter().map(|t| ticket_to_data(t, selected)).collect();
            models.tickets.set_vec(rows);
        }
        AppEvent::HomeTicketsUpdated(list) => {
            let selected = models.selected_ticket_id.as_deref();
            let rows: Vec<TicketItemData> =
                list.iter().map(|t| ticket_to_data(t, selected)).collect();
            models.home_tickets.set_vec(rows);
        }
        AppEvent::TicketSystemDataUpdated(opts) => {
            let map_opts = |v: &[app_model::TicketOptionVm]| -> Vec<TicketOptionData> {
                v.iter()
                    .map(|o| TicketOptionData {
                        id: SharedString::from(o.id.as_str()),
                        label: SharedString::from(o.label.as_str()),
                    })
                    .collect()
            };
            models.ticket_statuses.set_vec(map_opts(&opts.statuses));
            models.ticket_kinds.set_vec(map_opts(&opts.kinds));
            models.ticket_types.set_vec(map_opts(&opts.types));
            models.ticket_channels.set_vec(map_opts(&opts.channels));
        }
        AppEvent::TicketExecutorsUpdated(execs) => {
            if ui.get_ticket_create_open() {
                let cur_id = ui.get_ticket_create_executor_id().to_string();
                let still_valid = !cur_id.is_empty() && execs.iter().any(|o| o.id == cur_id);
                if !still_valid {
                    if let Some(me) = execs.iter().find(|o| o.id == models.own_agent_id) {
                        ui.set_ticket_create_executor_id(SharedString::from(me.id.as_str()));
                        ui.set_ticket_create_executor_name(SharedString::from(me.label.as_str()));
                    } else {
                        ui.set_ticket_create_executor_id(SharedString::default());
                        ui.set_ticket_create_executor_name(SharedString::default());
                    }
                }
            }
            let rows: Vec<TicketOptionData> = execs
                .into_iter()
                .map(|o| TicketOptionData {
                    id: SharedString::from(o.id),
                    label: SharedString::from(o.label),
                })
                .collect();
            models.ticket_executors.set_vec(rows);
        }
        AppEvent::TicketEditSaved { close_after, .. } => {
            if close_after {
                ui.set_ticket_detail_open(false);
            }
        }
        AppEvent::TicketDetailUpdated(detail) => {
            apply_ticket_detail(ui, models, *detail);
        }
        AppEvent::TicketCreateFormOpened(def) => {
            let map_opts = |v: Vec<app_model::TicketOptionVm>| -> Vec<TicketOptionData> {
                v.into_iter()
                    .map(|o| TicketOptionData {
                        id: SharedString::from(o.id),
                        label: SharedString::from(o.label),
                    })
                    .collect()
            };
            models.ticket_create_lines.set_vec(map_opts(def.lines));
            ui.set_ticket_create_line_id(SharedString::from(def.line_id));
            ui.set_ticket_create_line_name(SharedString::from(def.line_name));
            ui.set_ticket_create_initiator_id(SharedString::from(def.initiator_id));
            ui.set_ticket_create_initiator_name(SharedString::from(def.initiator_name));
            ui.set_ticket_create_executor_id(SharedString::from(def.executor_id));
            ui.set_ticket_create_executor_name(SharedString::from(def.executor_name));
            ui.set_ticket_create_kind_id(SharedString::default());
            ui.set_ticket_create_kind_name(SharedString::default());
            ui.set_ticket_create_type_id(SharedString::default());
            ui.set_ticket_create_type_name(SharedString::default());
            ui.set_ticket_create_channel_id(SharedString::from(def.channel_id));
            ui.set_ticket_create_channel_name(SharedString::from(def.channel_name));
            ui.set_ticket_create_status_id(SharedString::from(def.status_id));
            ui.set_ticket_create_status_name(SharedString::from(def.status_name));
            ui.set_ticket_create_priority_code(SharedString::from(def.priority_code));
            ui.set_ticket_create_priority_label(SharedString::from(def.priority_label));
            ui.set_ticket_create_summary(SharedString::from(def.summary));
            ui.set_ticket_create_description(SharedString::from(def.description));
            ui.set_ticket_create_result(SharedString::default());
            ui.set_ticket_create_duration_hhmm(SharedString::from("00:00"));
            ui.set_ticket_create_deadline(SharedString::default());
            ui.set_ticket_create_validation_error(SharedString::default());
            ui.set_ticket_create_submitting(false);
            ui.set_ticket_create_open(true);
        }
        AppEvent::TicketCreateKindsUpdated(kinds) => {
            let rows: Vec<TicketOptionData> = kinds
                .into_iter()
                .map(|o| TicketOptionData {
                    id: SharedString::from(o.id),
                    label: SharedString::from(o.label),
                })
                .collect();
            models.ticket_create_kinds.set_vec(rows);
        }
        AppEvent::TicketCreateTypesUpdated(types) => {
            let rows: Vec<TicketOptionData> = types
                .into_iter()
                .map(|o| TicketOptionData {
                    id: SharedString::from(o.id),
                    label: SharedString::from(o.label),
                })
                .collect();
            models.ticket_create_types.set_vec(rows);
        }
        AppEvent::TicketCreateClientsUpdated(clients) => {
            let rows: Vec<TicketOptionData> = clients
                .into_iter()
                .map(|o| TicketOptionData {
                    id: SharedString::from(o.id),
                    label: SharedString::from(o.label),
                })
                .collect();
            models.ticket_create_clients.set_vec(rows);
        }
        AppEvent::TicketCreated { .. } => {
            ui.set_ticket_create_submitting(false);
            ui.set_ticket_create_validation_error(SharedString::default());
            ui.set_ticket_create_open(false);
        }
        AppEvent::TicketCreateFailed(msg) => {
            ui.set_ticket_create_submitting(false);
            ui.set_ticket_create_validation_error(SharedString::from(msg.as_str()));
            show_transient_toast(ui.as_weak(), msg, true);
        }
        AppEvent::TicketFileUploadProgress {
            ticket_id,
            percent,
            label,
        } => {
            if models.selected_ticket_id.as_deref() == Some(ticket_id.as_str()) || percent < 0 {
                ui.set_ticket_upload_progress(percent);
                ui.set_ticket_upload_label(SharedString::from(label));
            }
        }
        AppEvent::TicketFileDeleted { .. } => {}
        AppEvent::FileReadyToOpen(path) => {
            if app_model::is_dangerous_extension(&path) {
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("файл")
                    .to_string();
                show_transient_toast(
                    ui.as_weak(),
                    format!("Заблокирован запуск потенциально опасного файла ({fname}) — открыта папка"),
                    true,
                );
                crate::platform::reveal_in_explorer(&path);
            } else {
                let _ = open::that(path);
            }
        }
        AppEvent::FileReadyToReveal(path) => {
            crate::platform::reveal_in_explorer(&path);
        }
    }
}

/// Formats remaining QR validity TTL as `"Обновится через MM:SS"` (or empty if unknown/expired).
pub fn format_qr_ttl_label(expired_at_ms: Option<i64>) -> String {
    let Some(exp) = expired_at_ms else {
        return String::new();
    };
    let rem_ms = exp.saturating_sub(chrono::Utc::now().timestamp_millis());
    if rem_ms <= 0 {
        return String::new();
    }
    let total_secs = (rem_ms + 999) / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("Обновится через {mins:02}:{secs:02}")
}
