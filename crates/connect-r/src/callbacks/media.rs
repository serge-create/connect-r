use app_model::AppCommand;
use slint::{ComponentHandle, Model, SharedString};
use crate::bridge;
use super::CallbackContext;

pub(super) fn bind(ctx: &CallbackContext<'_>) {
    let ui = ctx.ui;
    let controller = ctx.controller;
    let models = ctx.models;
    {
        let c = controller.clone();
        ui.on_attach_clicked(move || {
            let c2 = c.clone();
            std::thread::spawn(move || {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    c2.send(AppCommand::SendFile {
                        path,
                        comment: None,
                    });
                }
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_paste_check(move || {
            if let Some((filename, bytes)) = bridge::read_clipboard_image_png() {
                c.send(AppCommand::SendImageBytes { filename, bytes });
                true
            } else {
                false
            }
        });
    }
    {
        let c = controller.clone();
        ui.on_open_file(move |id| {
            c.send(AppCommand::OpenAttachment {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_cancel_download(move |id| {
            c.send(AppCommand::CancelDownload {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        ui.on_save_file_as(move |id| {
            let id_s = id.to_string();
            let suggested = {
                let m = m_rc.borrow();
                let raw = m
                    .msg_index
                    .get(&id_s)
                    .and_then(|&idx| m.messages.row_data(idx))
                    .map(|row| row.file_name.to_string());
                prepare_save_file_as_name(raw.as_deref())
            };
            let cc = c.clone();
            std::thread::spawn(move || {
                if let Some(dest) = rfd::FileDialog::new().set_file_name(&suggested).save_file() {
                    cc.send(AppCommand::SaveAttachmentAs {
                        message_id: id_s,
                        dest,
                    });
                }
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_show_file_in_folder(move |id| {
            c.send(AppCommand::ShowAttachmentInFolder {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_open_image(move |id| {
            let id_s = id.to_string();
            if let Some(w) = weak.upgrade() {
                let (title, preview) = {
                    let mut m = m_rc.borrow_mut();
                    m.viewer_message_id = Some(id_s.clone());
                    let title = m
                        .msg_index
                        .get(&id_s)
                        .and_then(|&idx| m.messages.row_data(idx))
                        .map(|r| r.file_name.to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Изображение".to_string());
                    let pv = m.previews.get(&id_s).cloned();
                    (title, pv)
                };
                w.set_viewer_title(SharedString::from(title));
                w.set_viewer_zoom(1.0);
                w.set_viewer_loading(true);
                if let Some(img) = preview {
                    w.set_viewer_image(img);
                }
                w.set_viewer_open(true);
                w.invoke_focus_lightbox();
            }
            c.send(AppCommand::RequestFullImage { message_id: id_s });
        });
    }
    {
        let c = controller.clone();
        ui.on_play_audio(move |id| {
            c.send(AppCommand::PlayPauseAudio {
                message_id: id.to_string(),
            });
        });
    }
    {
        let c = controller.clone();
        ui.on_stop_audio(move || {
            c.send(AppCommand::StopAudio);
        });
    }
    {
        let m_rc = models.clone();
        ui.on_save_viewer_image(move || {
            let saved = m_rc.borrow().viewer_last_frame.clone();
            if let Some((name, frame)) = saved {
                let safe_name = prepare_save_viewer_image_name(&name);
                std::thread::spawn(move || {
                    if let Some(dest) = rfd::FileDialog::new().set_file_name(&safe_name).save_file() {
                        let _ = bridge::save_frame_png(&frame, &dest);
                    }
                });
            }
        });
    }
    {
        let c = controller.clone();
        let m_rc = models.clone();
        let weak = ui.as_weak();
        ui.on_open_viewer_in_system(move || {
            let (mid, saved) = {
                let m = m_rc.borrow();
                (m.viewer_message_id.clone(), m.viewer_last_frame.clone())
            };
            if let Some(message_id) = mid {
                c.send(AppCommand::OpenAttachment { message_id });
            } else if let Some((name, frame)) = saved {
                let safe_name = prepare_save_viewer_image_name(&name);
                let dest = connect_core::default_data_dir()
                    .join("media")
                    .join(&safe_name);
                if let Some(parent) = dest.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if bridge::save_frame_png(&frame, &dest).is_ok() {
                    if app_model::is_dangerous_extension(&dest) {
                        bridge::show_transient_toast(
                            weak.clone(),
                            format!(
                                "Заблокирован запуск потенциально опасного файла ({safe_name}) — открыта папка"
                            ),
                            true,
                        );
                        crate::platform::reveal_in_explorer(&dest);
                    } else {
                        let _ = open::that(&dest);
                    }
                }
            }
        });
    }
}

/// Sanitizes the suggested filename for the OS "Save As…" dialog so remote
/// BiDi RLO overrides, path separators, control characters, and Windows
/// reserved device names cannot spoof extensions or escape directories.
pub(crate) fn prepare_save_file_as_name(raw_name: Option<&str>) -> String {
    let candidate = raw_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment.bin");
    let safe = app_model::sanitize_file_name(candidate);
    if safe.is_empty() {
        "attachment.bin".to_string()
    } else {
        safe
    }
}

/// Sanitizes the suggested filename for saving a viewer image and guarantees a
/// `.png` extension (matching `bridge::save_frame_png`).
pub(crate) fn prepare_save_viewer_image_name(raw_name: &str) -> String {
    let safe = app_model::sanitize_file_name(raw_name);
    if safe.to_ascii_lowercase().ends_with(".png") && safe.len() > 4 {
        return safe;
    }
    let stem = match safe.rsplit_once('.') {
        Some((s, _)) if !s.trim_matches(['.', ' ']).is_empty() => s,
        _ => safe.as_str(),
    };
    app_model::sanitize_file_name(&format!("{stem}.png"))
}

#[cfg(test)]
mod tests {
    use super::{prepare_save_file_as_name, prepare_save_viewer_image_name};

    #[test]
    fn prepare_save_file_as_name_strips_bidi_separators_and_reserved() {
        let rlo = prepare_save_file_as_name(Some("report\u{202E}fdp.exe"));
        assert!(!rlo.contains('\u{202E}'));
        assert_eq!(rlo, "reportfdp.exe");

        let traversal = prepare_save_file_as_name(Some("../../etc\\passwd.txt"));
        assert!(!traversal.contains('/'));
        assert!(!traversal.contains('\\'));

        assert_eq!(prepare_save_file_as_name(Some("CON.txt")), "_CON.txt");
        assert_eq!(prepare_save_file_as_name(Some("NUL")), "_NUL");
        assert_eq!(prepare_save_file_as_name(None), "attachment.bin");
        assert_eq!(prepare_save_file_as_name(Some("   ")), "attachment.bin");
    }

    #[test]
    fn prepare_save_viewer_image_name_sanitizes_and_enforces_png() {
        let rlo = prepare_save_viewer_image_name("photo\u{202E}gnp.exe");
        assert!(!rlo.contains('\u{202E}'));
        assert!(rlo.ends_with(".png"), "expected .png, got {rlo}");

        let sep = prepare_save_viewer_image_name(r"..\..\dir/shot.jpg");
        assert!(!sep.contains('/'));
        assert!(!sep.contains('\\'));
        assert!(sep.ends_with(".png"), "expected .png, got {sep}");

        let reserved = prepare_save_viewer_image_name("CON.jpg");
        assert_eq!(reserved, "_CON.png");

        assert_eq!(prepare_save_viewer_image_name("screenshot.png"), "screenshot.png");
        assert_eq!(prepare_save_viewer_image_name("SCREEN.PNG"), "SCREEN.PNG");
        assert_eq!(prepare_save_viewer_image_name(""), "file.png");
    }
}
