use std::path::{Path, PathBuf};

use chrono::Utc;
use tracing::{info, warn};
use uuid::Uuid;

use crate::api::{md5_bytes_hex, ProgressCallback};
use crate::error::ConnectError;
use crate::models::{
    ChatKind, ChatMessage, ChatSummary, CheckFileUploadedRequest, SessionState, UploadedFile,
};

use super::{ConnectService, MAX_UPLOAD_FILE_BYTES};

const MAX_MEDIA_BYTES: usize = 15 * 1024 * 1024;

impl ConnectService {
    // ------------------------------------------------------------------------
    // Attachments: upload / download
    // ------------------------------------------------------------------------

    /// Uploads a local file as an attachment to `chat` and stores the message in
    /// SQLite. The comment (if any) is sent both as the multipart `comment` field
    /// and as the cached message text; an empty comment falls back to
    /// `[Файл: <name>]`.
    pub async fn send_file(
        &self,
        chat: &ChatSummary,
        file_path: &Path,
        comment: &str,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        self.send_file_with_progress(chat, file_path, comment, None)
            .await
    }

    pub async fn send_file_with_progress(
        &self,
        chat: &ChatSummary,
        file_path: &Path,
        comment: &str,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<ChatMessage>, ConnectError> {
        let file_name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ConnectError::File(format!(
                    "не удалось определить имя файла: {}",
                    file_path.display()
                ))
            })?;

        let meta = tokio::fs::metadata(file_path)
            .await
            .map_err(|e| ConnectError::File(format!("{}: {e}", file_path.display())))?;
        if !meta.is_file() {
            return Err(ConnectError::File(format!(
                "выбранный путь не является файлом: {}",
                file_path.display()
            )));
        }
        if meta.len() > MAX_UPLOAD_FILE_BYTES {
            return Err(ConnectError::FileTooLarge);
        }

        let raw = tokio::fs::read(file_path)
            .await
            .map_err(|e| ConnectError::File(format!("{}: {e}", file_path.display())))?;
        let data = bytes::Bytes::from(raw);
        let file_size = data.len() as i64;
        let md5 = md5_bytes_hex(&data);
        let file_kind = file_kind_for_name(&file_name);
        let comment_trimmed = comment.trim();
        let text = if comment_trimmed.is_empty() {
            format!("[Файл: {file_name}]")
        } else {
            comment_trimmed.to_string()
        };

        let session = self
            .load_saved_session()?
            .ok_or(ConnectError::NotAuthenticated)?;
        let (contact_type, to, line_id) = attachment_target(chat, &session);
        let msg_id = Uuid::new_v4().to_string();
        let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
        let local_path = file_path.to_string_lossy().to_string();

        let mut optimistic = ChatMessage {
            id: msg_id.clone(),
            chat_key: chat.chat_key.clone(),
            author_id: session.agent_id.clone(),
            author_name: session.user_display_name.clone(),
            author_avatar_url: None,
            text: text.clone(),
            raw_message: None,
            time: now_iso.clone(),
            read_time: None,
            state: "sending".to_string(),
            msg_type: 70,
            is_outgoing: true,
            file_id: None,
            file_name: Some(file_name.clone()),
            file_url: None,
            file_size: Some(file_size),
            local_path: Some(local_path),
            is_edited: false,
            is_pinned: false,
            reply_to_id: None,
            reply_preview: None,
            forward_from: None,
            reactions: Vec::new(),
            preview_url: None,
            audio_duration: None,
        };

        {
            let mut opt_c = optimistic.clone();
            let ck = chat.chat_key.clone();
            let text_c = text.clone();
            let own_id = session.agent_id.clone();
            optimistic.author_avatar_url = self
                .with_store_blocking(move |store| {
                    let avatar = store
                        .load_agent_avatars_map()
                        .ok()
                        .and_then(|m| m.get(&own_id).cloned());
                    opt_c.author_avatar_url = avatar.clone();
                    store.upsert_messages(&[opt_c.clone()])?;
                    store.update_chat_last_message_from(&ck, &opt_c, &text_c, false)?;
                    Ok(avatar)
                })
                .await?;
        }

        let res = self
            .with_reauth_for(&session, |sess| {
                let data = data.clone();
                let progress = progress.clone();
                let msg_id = &msg_id;
                let file_name = &file_name;
                let contact_type = &contact_type;
                let to = &to;
                let line_id = line_id.as_deref();
                let md5 = &md5;
                async move {
                    self.upload_with_session(
                        &sess,
                        msg_id,
                        file_name,
                        file_kind,
                        contact_type,
                        to,
                        line_id,
                        md5,
                        comment_trimmed,
                        data,
                        progress,
                    )
                    .await
                }
            })
            .await;

        match res {
            Ok(uploaded) => {
                optimistic.state = "sent".to_string();
                if !uploaded.file_id.trim().is_empty() {
                    optimistic.file_id = Some(uploaded.file_id.trim().to_string());
                }
                if !uploaded.url.trim().is_empty() {
                    optimistic.file_url = Some(uploaded.url.trim().to_string());
                }
                if uploaded.size > 0 {
                    optimistic.file_size = Some(uploaded.size);
                }
                let ck = chat.chat_key.clone();
                self.with_store_blocking(move |store| {
                    store.upsert_messages(&[optimistic])?;
                    store.load_messages(&ck)
                })
                .await
            }
            Err(e) => {
                optimistic.state = "failed".to_string();
                let _ = self
                    .with_store_blocking(move |store| store.upsert_messages(&[optimistic]))
                    .await;
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_with_session(
        &self,
        session: &SessionState,
        message_id: &str,
        file_name: &str,
        file_kind: &str,
        contact_type: &str,
        to: &str,
        line_id: Option<&str>,
        md5: &str,
        comment: &str,
        data: bytes::Bytes,
        progress: Option<ProgressCallback>,
    ) -> Result<UploadedFile, ConnectError> {
        if session.fs_url.trim().is_empty() {
            return Err(ConnectError::FilesUnavailable);
        }
        let check = CheckFileUploadedRequest {
            id: message_id.to_string(),
            name: file_name.to_string(),
            hash: md5.to_string(),
            file_type: file_kind.to_string(),
            contact_type: Some(contact_type.to_string()),
            to: Some(to.to_string()),
            line_id: line_id
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string),
            request_id: None,
            comment: if comment.trim().is_empty() {
                None
            } else {
                Some(comment.trim().to_string())
            },
            duration: None,
            signal: None,
            mentions: Some(Vec::new()),
        };

        if let Some(existing) = self
            .api
            .check_file_uploaded(&session.fs_url, &session.token, &check)
            .await?
        {
            info!(file_id = %existing.file_id, "FS server already has the file; upload skipped");
            if let Some(ref cb) = progress {
                let len = data.len() as u64;
                cb(len, Some(len));
            }
            return Ok(existing);
        }

        self.api
            .upload_file_with_progress(
                &session.fs_url,
                &session.token,
                file_kind,
                contact_type,
                message_id,
                to,
                line_id,
                md5,
                file_name,
                if comment.trim().is_empty() {
                    None
                } else {
                    Some(comment.trim())
                },
                data,
                progress,
            )
            .await
    }

    /// Downloads the attachment of `message` to `dest_path`, updates the cached
    /// message `local_path` in SQLite and returns the saved path.
    pub async fn download_attachment_to(
        &self,
        message: &ChatMessage,
        dest_path: &Path,
    ) -> Result<PathBuf, ConnectError> {
        self.download_attachment_to_with_progress(message, dest_path, None)
            .await
    }

    pub async fn download_attachment_to_with_progress(
        &self,
        message: &ChatMessage,
        dest_path: &Path,
        progress: Option<ProgressCallback>,
    ) -> Result<PathBuf, ConnectError> {
        self.download_attachment_to_with_limit(
            message,
            dest_path,
            MAX_UPLOAD_FILE_BYTES,
            progress,
        )
        .await
    }

    /// Streams an attachment directly to `dest_path` enforcing an explicit
    /// `max_bytes` ceiling (capped at [`MAX_UPLOAD_FILE_BYTES`]).
    pub async fn download_attachment_to_with_limit(
        &self,
        message: &ChatMessage,
        dest_path: &Path,
        max_bytes: u64,
        progress: Option<ProgressCallback>,
    ) -> Result<PathBuf, ConnectError> {
        let effective_limit = max_bytes.min(MAX_UPLOAD_FILE_BYTES);
        self.with_reauth(|sess| {
            let progress = progress.clone();
            async move {
                self.download_to_file_with_session(
                    &sess,
                    message,
                    dest_path,
                    Some(effective_limit),
                    progress,
                )
                .await
            }
        })
        .await?;

        let local = dest_path.to_string_lossy().to_string();
        let ck = message.chat_key.clone();
        let mid = message.id.clone();
        self.with_store_blocking(move |store| store.update_message_local_path(&ck, &mid, &local))
            .await?;
        Ok(dest_path.to_path_buf())
    }

    pub async fn fetch_media_bytes(&self, url: &str) -> Result<Vec<u8>, ConnectError> {
        self.with_reauth(|sess| async move {
            self.api
                .download_media_bytes(&sess.fs_url, &sess.rest_url, &sess.token, url, MAX_MEDIA_BYTES)
                .await
        })
        .await
    }

    pub async fn download_attachment_bytes(
        &self,
        message: &ChatMessage,
    ) -> Result<Vec<u8>, ConnectError> {
        self.download_attachment_bytes_limited(message, MAX_MEDIA_BYTES)
            .await
    }

    pub async fn download_attachment_bytes_limited(
        &self,
        message: &ChatMessage,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ConnectError> {
        self.with_reauth(|sess| async move {
            self.download_with_session_limited(&sess, message, Some(max_bytes), None)
                .await
        })
        .await
    }

    async fn download_to_file_with_session(
        &self,
        session: &SessionState,
        message: &ChatMessage,
        dest_path: &Path,
        max_bytes: Option<u64>,
        progress: Option<ProgressCallback>,
    ) -> Result<u64, ConnectError> {
        let file_id = message
            .file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let file_url = message
            .file_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(id) = file_id {
            if !session.fs_url.trim().is_empty() {
                match self
                    .api
                    .download_by_file_id_to_file(
                        &session.fs_url,
                        &session.token,
                        id,
                        dest_path,
                        max_bytes,
                        progress.clone(),
                    )
                    .await
                {
                    Ok(written) => return Ok(written),
                    Err(ConnectError::TokenExpired) => return Err(ConnectError::TokenExpired),
                    Err(ConnectError::FileTooLarge) => return Err(ConnectError::FileTooLarge),
                    Err(err) => {
                        if let Some(url) = file_url {
                            warn!(error = %err, "download_by_file_id_to_file failed, falling back to direct file_url");
                            return self
                                .api
                                .download_by_url_to_file(
                                    &session.fs_url,
                                    &session.rest_url,
                                    &session.token,
                                    url,
                                    dest_path,
                                    max_bytes,
                                    progress,
                                )
                                .await;
                        }
                        return Err(err);
                    }
                }
            } else if file_url.is_none() {
                return Err(ConnectError::FilesUnavailable);
            }
        }
        if let Some(url) = file_url {
            return self
                .api
                .download_by_url_to_file(
                    &session.fs_url,
                    &session.rest_url,
                    &session.token,
                    url,
                    dest_path,
                    max_bytes,
                    progress,
                )
                .await;
        }
        Err(ConnectError::NoAttachment)
    }

    async fn download_with_session_limited(
        &self,
        session: &SessionState,
        message: &ChatMessage,
        max_bytes: Option<usize>,
        progress: Option<ProgressCallback>,
    ) -> Result<Vec<u8>, ConnectError> {
        let file_id = message
            .file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let file_url = message
            .file_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(id) = file_id {
            if !session.fs_url.trim().is_empty() {
                match self
                    .api
                    .download_by_file_id_with_progress(
                        &session.fs_url,
                        &session.token,
                        id,
                        max_bytes,
                        progress.clone(),
                    )
                    .await
                {
                    Ok(bytes) => return Ok(bytes),
                    Err(ConnectError::TokenExpired) => return Err(ConnectError::TokenExpired),
                    Err(ConnectError::FileTooLarge) => return Err(ConnectError::FileTooLarge),
                    Err(err) => {
                        if let Some(url) = file_url {
                            warn!(error = %err, "download_by_file_id failed, falling back to direct file_url");
                            return match max_bytes {
                                Some(limit) => {
                                    self.api
                                        .download_media_bytes(
                                            &session.fs_url,
                                            &session.rest_url,
                                            &session.token,
                                            url,
                                            limit,
                                        )
                                        .await
                                }
                                None => {
                                    self.api
                                        .download_by_url_with_progress(
                                            &session.fs_url,
                                            &session.rest_url,
                                            &session.token,
                                            url,
                                            progress,
                                        )
                                        .await
                                }
                            };
                        }
                        return Err(err);
                    }
                }
            } else if file_url.is_none() {
                return Err(ConnectError::FilesUnavailable);
            }
        }
        if let Some(url) = file_url {
            return match max_bytes {
                Some(limit) => {
                    self.api
                        .download_media_bytes(
                            &session.fs_url,
                            &session.rest_url,
                            &session.token,
                            url,
                            limit,
                        )
                        .await
                }
                None => {
                    self.api
                        .download_by_url_with_progress(
                            &session.fs_url,
                            &session.rest_url,
                            &session.token,
                            url,
                            progress,
                        )
                        .await
                }
            };
        }
        Err(ConnectError::NoAttachment)
    }
}

fn file_kind_for_name(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" => "image",
        _ => "binary",
    }
}

/// Maps a chat to the FSApi contact type/target:
/// P2P/business -> `colleague` + recipient agent ID; conference -> `conference`
/// + conference ID; support line -> `line` + owner user ID + `line_id`.
fn attachment_target(chat: &ChatSummary, session: &SessionState) -> (String, String, Option<String>) {
    match chat.kind {
        ChatKind::P2P | ChatKind::BusinessContact => (
            "colleague".to_string(),
            chat.target_id.clone(),
            None,
        ),
        ChatKind::Conference => ("conference".to_string(), chat.target_id.clone(), None),
        ChatKind::SupportLineReceived | ChatKind::SupportLineProvided => {
            let line_id = chat
                .line_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| chat.target_id.clone());
            let owner = chat
                .user_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| session.agent_id.clone());
            ("line".to_string(), owner, Some(line_id))
        }
    }
}


const MAX_PATH_SEGMENT_CHARS: usize = 120;
const MAX_PRESERVED_EXT_CHARS: usize = 16;

fn is_windows_reserved_stem(stem: &str) -> bool {
    let upper = stem.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub(super) fn sanitize_path_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !crate::models::is_bidi_control(c))
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        return fallback.to_string();
    }

    let first_component = trimmed.split('.').next().unwrap_or("");
    let guarded = if is_windows_reserved_stem(first_component) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    };

    // Preserve the final extension during truncation so long filenames like
    // `<116 chars>.xll.pdf` or `<116 chars>.exe.<17 chars>` cannot be truncated
    // into an inner extension like `.xll` or `.exe`.
    let result = if let Some((stem, ext)) = guarded.rsplit_once('.') {
        let ext_clean = ext.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
        if !stem.is_empty() && !ext_clean.is_empty() {
            let ext_chars = ext_clean.chars().count();
            let preserved_ext: String = if ext_chars <= MAX_PRESERVED_EXT_CHARS {
                ext_clean.to_string()
            } else {
                // Truncate overlong extensions instead of dropping them, and replace
                // whitespace with `_` so trimming cannot collapse it into a shorter/inner ext.
                ext_clean
                    .chars()
                    .map(|c| if c.is_whitespace() { '_' } else { c })
                    .take(MAX_PRESERVED_EXT_CHARS)
                    .collect()
            };
            let preserved_ext_chars = preserved_ext.chars().count();
            let max_stem_chars = MAX_PATH_SEGMENT_CHARS.saturating_sub(preserved_ext_chars + 1);
            let truncated_stem: String = stem.chars().take(max_stem_chars).collect();
            let trimmed_stem =
                truncated_stem.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
            let safe_stem = if trimmed_stem.is_empty() {
                "file"
            } else {
                trimmed_stem
            };
            format!("{safe_stem}.{preserved_ext}")
        } else {
            let truncated: String = guarded.chars().take(MAX_PATH_SEGMENT_CHARS).collect();
            truncated
                .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
                .to_string()
        }
    } else {
        let truncated: String = guarded.chars().take(MAX_PATH_SEGMENT_CHARS).collect();
        truncated
            .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
            .to_string()
    };

    let final_clean = result.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    if final_clean.is_empty() {
        return fallback.to_string();
    }
    let final_first = final_clean.split('.').next().unwrap_or("");
    if is_windows_reserved_stem(final_first) {
        format!("_{final_clean}")
    } else {
        final_clean.to_string()
    }
}

