use thiserror::Error;

#[derive(Debug, Error, Clone)]
pub enum ConnectError {
    #[error("File server is not configured in session")]
    FilesUnavailable,

    #[error("Empty login")]
    EmptyLogin,

    #[error("Empty password")]
    EmptyPassword,

    #[error("Invalid server URL: {0}")]
    InvalidServerUrl(String),

    #[error("Login not found on server")]
    WrongLogin,

    #[error("Wrong password")]
    WrongPassword,

    #[error("Active session limit exceeded")]
    SessionLimit,

    #[error("Too many login attempts, retry after {0}s")]
    RateLimited(u64),

    #[error("Session token expired")]
    TokenExpired,

    #[error("Not authenticated")]
    NotAuthenticated,

    #[error("Original 1C-Connect session not found")]
    OriginalSessionNotFound,

    #[error("Network error: {0}")]
    Network(String),

    #[error("Server returned HTTP {status}: {body}")]
    ServerError { status: u16, body: String },

    #[error("Ticket validation error: {0}")]
    TicketValidation(String),

    #[error("Failed to parse server response: {0}")]
    Deserialization(String),

    #[error("Local database error: {0}")]
    Storage(String),

    #[error("File operation error: {0}")]
    File(String),

    #[error("File is too large for upload (HTTP 413)")]
    FileTooLarge,

    #[error("Maximum number of files per ticket reached (HTTP 413)")]
    TicketFileLimitReached,

    #[error("Message has no downloadable attachment")]
    NoAttachment,
}

impl ConnectError {
    pub fn user_message_ru(&self) -> String {
        match self {
            ConnectError::EmptyLogin => "Введите логин (email или имя пользователя).".to_string(),
            ConnectError::FilesUnavailable => {
                "Сервер файлов недоступен: перезайдите в аккаунт, чтобы получить его адрес."
                    .to_string()
            }
            ConnectError::EmptyPassword => "Введите пароль.".to_string(),
            ConnectError::InvalidServerUrl(url) => {
                format!("Некорректный адрес сервера: {url}")
            }
            ConnectError::WrongLogin => {
                "Пользователь с таким логином не найден на сервере.".to_string()
            }
            ConnectError::WrongPassword => "Неверный логин или пароль.".to_string(),
            ConnectError::SessionLimit => {
                "Превышен лимит активных сессий. Завершите лишние сессии на других устройствах."
                    .to_string()
            }
            ConnectError::RateLimited(sec) => {
                if *sec > 0 {
                    format!(
                        "Слишком много попыток входа. Повторите попытку через {} сек.",
                        sec
                    )
                } else {
                    "Слишком много попыток входа. Попробуйте позже.".to_string()
                }
            }
            ConnectError::TokenExpired => {
                "Сессия истекла. Выполните вход повторно.".to_string()
            }
            ConnectError::NotAuthenticated => "Требуется авторизация.".to_string(),
            ConnectError::OriginalSessionNotFound => {
                "Активная сессия оригинального 1С-Коннект не найдена.".to_string()
            }
            ConnectError::Network(msg) => {
                format!("Нет сети или сервер недоступен ({msg}).")
            }
            ConnectError::ServerError { status, body } => {
                if body.trim().is_empty() {
                    format!("Ошибка сервера (HTTP {status}).")
                } else {
                    let short: String = body.chars().take(180).collect();
                    format!("Ошибка сервера (HTTP {status}): {short}")
                }
            }
            ConnectError::TicketValidation(msg) => msg.clone(),
            ConnectError::Deserialization(msg) => {
                format!("Неожиданный формат ответа сервера: {msg}")
            }
            ConnectError::Storage(msg) => format!("Ошибка локальной базы данных: {msg}"),
            ConnectError::File(msg) => format!("Ошибка работы с файлом: {msg}"),
            ConnectError::FileTooLarge => {
                "Файл слишком большой для отправки на сервер (HTTP 413).".to_string()
            }
            ConnectError::TicketFileLimitReached => {
                "Превышено максимальное количество файлов в заявке (HTTP 413).".to_string()
            }
            ConnectError::NoAttachment => "У сообщения нет вложения для скачивания.".to_string(),
        }
    }

    /// Errors that mean the saved session cannot be used anymore and the user
    /// must authenticate again (as opposed to transient network/server faults).
    pub fn is_auth_failure(&self) -> bool {
        matches!(
            self,
            ConnectError::WrongLogin
                | ConnectError::WrongPassword
                | ConnectError::SessionLimit
                | ConnectError::RateLimited(_)
                | ConnectError::TokenExpired
                | ConnectError::NotAuthenticated
        )
    }
}
