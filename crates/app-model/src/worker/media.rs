use std::path::PathBuf;
use std::sync::Arc;
use crate::events::AppEvent;

use super::WorkerState;

impl WorkerState {
    pub(super) async fn cmd_send_file(&mut self, path: PathBuf, comment: Option<String>) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(chat) = self.find_chat(&chat_key) else {
            return;
        };
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("файл")
            .to_string();
        (self.sink)(AppEvent::UploadProgress {
            percent: 0,
            label: format!("Отправка {fname}…"),
        });
        let sink_c = self.sink.clone();
        let fname_c = fname.clone();
        let cb: connect_core::ProgressCallback = Arc::new(move |done: u64, total: Option<u64>| {
            let pct = match total {
                Some(t) if t > 0 => ((done as f64 / t as f64) * 100.0).round().clamp(0.0, 100.0) as i32,
                _ => 50,
            };
            sink_c(AppEvent::UploadProgress {
                percent: pct,
                label: format!("Отправка {fname_c} ({pct}%)"),
            });
        });
        let res = self
            .service
            .send_file_with_progress(&chat, &path, comment.as_deref().unwrap_or(""), Some(cb))
            .await;
        (self.sink)(AppEvent::UploadProgress {
            percent: -1,
            label: String::new(),
        });
        match res {
            Ok(msgs) => {
                self.active_messages = msgs;
                self.enrich_active_messages();
                if let Some(last) = self.active_messages.last().cloned() {
                    self.apply_last_message_to_chat(&chat_key, &last);
                }
                self.emit_active_feed(true);
                self.emit_single_chat_update(&chat_key);
                self.queue_visible_previews();
            }
            Err(err) => (self.sink)(AppEvent::ErrorToast(err.user_message_ru())),
        }
    }

    pub(super) async fn cmd_send_image_bytes(&mut self, filename: String, bytes: Vec<u8>) {
        let dir = self.config.media_dir.join("clipboard");
        let _ = tokio::fs::create_dir_all(&dir).await;
        let path = dir.join(filename);
        if let Err(e) = tokio::fs::write(&path, bytes).await {
            (self.sink)(AppEvent::ErrorToast(format!("Ошибка сохранения из буфера: {e}")));
            return;
        }
        self.cmd_send_file(path, None).await;
    }

    pub(super) fn cmd_cancel_download(&mut self, message_id: String) {
        let handle = self
            .active_downloads
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&message_id));
        if let Some(h) = handle {
            h.abort();
            if let Some(chat_key) = self.active_chat_key.clone() {
                (self.sink)(AppEvent::TransferProgress {
                    chat_key,
                    message_id,
                    percent: -1,
                    label: String::new(),
                });
            }
            (self.sink)(AppEvent::InfoToast("Загрузка отменена".to_string()));
        }
    }

    pub(super) async fn cmd_download_attachment(
        &mut self,
        message_id: String,
        reveal_after: bool,
        open_after: bool,
        explicit_dest: Option<PathBuf>,
    ) {
        let Some(chat_key) = self.active_chat_key.clone() else {
            return;
        };
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id).cloned() else {
            return;
        };
        if let Ok(map) = self.active_downloads.lock() {
            if map.contains_key(&message_id) {
                return;
            }
        }

        let base_downloads = self.resolved_downloads_dir();
        let is_save_as = explicit_dest.is_some();
        let dest = if let Some(d) = explicit_dest {
            d
        } else if let Some(ref lp) = msg.local_path {
            if !lp.trim().is_empty() && std::path::Path::new(lp).exists() {
                (self.sink)(AppEvent::FileDownloadedState {
                    chat_key,
                    message_id,
                    downloaded: true,
                });
                if reveal_after {
                    (self.sink)(AppEvent::FileReadyToReveal(PathBuf::from(lp)));
                } else if open_after {
                    (self.sink)(AppEvent::FileReadyToOpen(PathBuf::from(lp)));
                }
                return;
            }
            let dest = crate::state::expected_download_path_in(&base_downloads, &msg);
            if let Some(parent) = dest.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            dest
        } else {
            let dest = crate::state::expected_download_path_in(&base_downloads, &msg);
            if let Some(parent) = dest.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            dest
        };

        if !is_save_as && dest.exists() {
            (self.sink)(AppEvent::FileDownloadedState {
                chat_key,
                message_id,
                downloaded: true,
            });
            if reveal_after {
                (self.sink)(AppEvent::FileReadyToReveal(dest));
            } else if open_after {
                (self.sink)(AppEvent::FileReadyToOpen(dest));
            } else {
                (self.sink)(AppEvent::InfoToast(format!(
                    "Файл уже скачан: {}",
                    dest.display()
                )));
            }
            return;
        }

        (self.sink)(AppEvent::TransferProgress {
            chat_key: chat_key.clone(),
            message_id: message_id.clone(),
            percent: 0,
            label: "0%".to_string(),
        });

        let service = self.service.clone();
        let sink = self.sink.clone();
        let active_downloads = self.active_downloads.clone();
        let mid_key = message_id.clone();

        let join = tokio::spawn(async move {
            let sink_c = sink.clone();
            let ck = chat_key.clone();
            let mid = message_id.clone();
            let cb: connect_core::ProgressCallback = Arc::new(move |done: u64, total: Option<u64>| {
                let pct = match total {
                    Some(t) if t > 0 => ((done as f64 / t as f64) * 100.0).round().clamp(0.0, 100.0) as i32,
                    _ => 50,
                };
                sink_c(AppEvent::TransferProgress {
                    chat_key: ck.clone(),
                    message_id: mid.clone(),
                    percent: pct,
                    label: format!("{pct}%"),
                });
            });

            let res = service
                .download_attachment_to_with_progress(&msg, &dest, Some(cb))
                .await;

            if let Ok(mut map) = active_downloads.lock() {
                map.remove(&message_id);
            }

            sink(AppEvent::TransferProgress {
                chat_key: chat_key.clone(),
                message_id: message_id.clone(),
                percent: -1,
                label: String::new(),
            });

            match res {
                Ok(_) => {
                    if !is_save_as {
                        sink(AppEvent::FileDownloadedState {
                            chat_key,
                            message_id,
                            downloaded: true,
                        });
                    }
                    if reveal_after {
                        sink(AppEvent::FileReadyToReveal(dest));
                    } else if open_after {
                        sink(AppEvent::FileReadyToOpen(dest));
                    } else {
                        sink(AppEvent::InfoToast(format!(
                            "Файл сохранён: {}",
                            dest.display()
                        )));
                    }
                }
                Err(err) => sink(AppEvent::ErrorToast(err.user_message_ru())),
            }
        });

        if let Ok(mut map) = self.active_downloads.lock() {
            map.insert(mid_key, join.abort_handle());
        }
    }

    /// Background streaming auto-download for an eligible incoming chat attachment.
    /// Skips dangerous extensions (checked on both raw and sanitized destination paths),
    /// already-downloaded files, and active transfers, and enforces the user's configured
    /// `max_size_mb` ceiling at download time even if XMPP metadata spoofed `file_size`.
    pub(super) fn spawn_auto_download_attachment(
        &self,
        chat_key: String,
        msg: connect_core::ChatMessage,
    ) {
        let base_downloads = self.resolved_downloads_dir();
        let dest = crate::state::expected_download_path_in(&base_downloads, &msg);
        if connect_core::is_dangerous_extension(&dest) {
            return;
        }
        if let Some(ref name) = msg.file_name {
            if connect_core::is_dangerous_extension(std::path::Path::new(name)) {
                return;
            }
        }
        if crate::state::is_attachment_downloaded_in(&base_downloads, &msg) {
            return;
        }
        let message_id = msg.id.clone();
        if let Ok(map) = self.active_downloads.lock() {
            if map.contains_key(&message_id) {
                return;
            }
        }
        let max_bytes = if self.auto_download_settings.max_size_mb > 0 {
            u64::from(self.auto_download_settings.max_size_mb)
                .saturating_mul(1024 * 1024)
                .min(connect_core::MAX_UPLOAD_FILE_BYTES)
        } else {
            connect_core::MAX_UPLOAD_FILE_BYTES
        };
        let service = self.service.clone();
        let sink = self.sink.clone();
        let active_downloads = self.active_downloads.clone();
        let mid_key = message_id.clone();

        let join = tokio::spawn(async move {
            if let Some(parent) = dest.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            let res = service
                .download_attachment_to_with_limit(&msg, &dest, max_bytes, None)
                .await;
            if let Ok(mut map) = active_downloads.lock() {
                map.remove(&message_id);
            }
            if res.is_ok() {
                sink(AppEvent::FileDownloadedState {
                    chat_key,
                    message_id,
                    downloaded: true,
                });
            }
        });

        if let Ok(mut map) = self.active_downloads.lock() {
            map.insert(mid_key, join.abort_handle());
        }
    }

    pub(super) fn cmd_request_avatar(&self, url: String) {
        let media = self.media.clone();
        let svc = self.service.clone();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            if let Some(frame) = media.fetch_avatar(&url, &svc).await {
                sink(AppEvent::AvatarReady { url, frame });
            }
        });
    }

    pub(super) fn cmd_request_own_avatar(&self, url: String) {
        let media = self.media.clone();
        let svc = self.service.clone();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            if let Some(frame) = media.fetch_avatar(&url, &svc).await {
                sink(AppEvent::OwnAvatarReady { url, frame });
            }
        });
    }

    pub(super) fn cmd_request_preview(&self, message_id: String) {
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id).cloned() else {
            return;
        };
        let media = self.media.clone();
        let svc = self.service.clone();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            if let Some(frame) = media.fetch_preview(&msg, &svc).await {
                sink(AppEvent::PreviewReady { message_id, frame });
            }
        });
    }

    pub(super) fn cmd_request_full_image(&self, message_id: String) {
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id).cloned() else {
            return;
        };
        let fname = msg.file_name.clone().unwrap_or_else(|| "image.png".to_string());
        let media = self.media.clone();
        let svc = self.service.clone();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            if let Some(frame) = media.fetch_full_image(&msg, &svc).await {
                sink(AppEvent::FullImageReady {
                    message_id,
                    file_name: fname,
                    frame,
                });
            } else {
                sink(AppEvent::ErrorToast("Не удалось загрузить изображение".to_string()));
            }
        });
    }

    pub(super) fn queue_visible_previews(&self) {
        for msg in self.active_messages.iter().rev().take(40) {
            if msg.is_image_attachment() {
                self.cmd_request_preview(msg.id.clone());
            }
        }
    }

    pub(super) async fn cmd_play_pause_audio(&mut self, message_id: String) {
        if self.audio.current_playing().as_deref() == Some(message_id.as_str()) {
            self.audio.toggle_file(message_id, PathBuf::new());
            return;
        }
        let Some(msg) = self.active_messages.iter().find(|m| m.id == message_id).cloned() else {
            return;
        };
        if !crate::state::is_safe_audio_message(&msg) {
            (self.sink)(AppEvent::ErrorToast(
                "Заблокировано воспроизведение: файл не имеет допустимого аудио-расширения"
                    .to_string(),
            ));
            return;
        }
        let path = if let Some(ref lp) = msg.local_path {
            let lp_path = std::path::Path::new(lp);
            if lp_path.exists() {
                if !crate::state::has_allowed_audio_extension(lp_path) {
                    (self.sink)(AppEvent::ErrorToast(
                        "Заблокировано воспроизведение: недопустимое расширение локального файла"
                            .to_string(),
                    ));
                    return;
                }
                PathBuf::from(lp)
            } else {
                let dest = crate::state::expected_audio_path(&self.config.media_dir, &msg);
                if let Some(parent) = dest.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                if let Err(e) = self.service.download_attachment_to(&msg, &dest).await {
                    (self.sink)(AppEvent::ErrorToast(e.user_message_ru()));
                    return;
                }
                dest
            }
        } else {
            let dest = crate::state::expected_audio_path(&self.config.media_dir, &msg);
            if let Some(parent) = dest.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            if !dest.exists() {
                if let Err(e) = self.service.download_attachment_to(&msg, &dest).await {
                    (self.sink)(AppEvent::ErrorToast(e.user_message_ru()));
                    return;
                }
            }
            dest
        };
        self.audio.toggle_file(message_id, path);
    }

}
