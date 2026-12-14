use serde::Serialize;
use thiserror::Error;

/// Domain-level errors across the `meetup.` backend.
#[derive(Debug, Error)]
pub enum MeetupError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),

    #[error("ошибка базы данных: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("ошибка сериализации: {0}")]
    Json(#[from] serde_json::Error),

    #[error("ошибка медиа: {0}")]
    Media(String),

    #[error("ошибка модели: {0}")]
    Model(String),

    #[error("ошибка движка распознавания: {0}")]
    Engine(String),

    #[error("ошибка загрузки: {0}")]
    Download(String),

    #[error("некорректные данные: {0}")]
    InvalidInput(String),

    #[error("ошибка AI: {0}")]
    Ai(String),

    #[error("операция остановлена пользователем")]
    Cancelled,
}

/// Serializable error returned across Tauri IPC command boundaries.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl CommandError {
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<MeetupError> for CommandError {
    fn from(err: MeetupError) -> Self {
        let code = match &err {
            MeetupError::Io(_) => "io",
            MeetupError::Database(_) => "database",
            MeetupError::Json(_) => "json",
            MeetupError::Media(_) => "media",
            MeetupError::Model(_) => "model",
            MeetupError::Engine(_) => "engine",
            MeetupError::Download(_) => "download",
            MeetupError::InvalidInput(_) => "invalid_input",
            MeetupError::Ai(_) => "ai",
            MeetupError::Cancelled => "cancelled",
        };
        Self {
            code: code.to_string(),
            message: err.to_string(),
        }
    }
}

impl From<anyhow::Error> for CommandError {
    fn from(err: anyhow::Error) -> Self {
        Self {
            code: "internal".to_string(),
            message: format!("{err:#}"),
        }
    }
}

pub type AppResult<T> = Result<T, MeetupError>;
pub type CmdResult<T> = Result<T, CommandError>;
