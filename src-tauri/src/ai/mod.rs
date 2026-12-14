use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{AppResult, MeetupError};
use crate::export::render_aligned_multipass_sections;
use crate::storage::{ProjectDetail, Storage, TranscriptPass};
use crate::vocabulary::VocabEntry;

/// Default local OpenAI-compatible base URL (Ollama / llama-server / LM Studio).
const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434/v1";
/// Default system prompt preset identifier.
const DEFAULT_PRESET: &str = "meetup_standard";
/// Maximum error response body bytes read for diagnostics.
const MAX_ERROR_BODY_BYTES: usize = 8 * 1024;

/// OpenAI-compatible AI provider settings persisted locally in SQLite.
/// `api_key` is strictly optional: empty or whitespace omits the `Authorization` header.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    pub base_url: String,
    pub api_key: String,
    pub model_name: String,
    pub system_prompt_preset: String,
    pub temperature: f32,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            api_key: String::new(),
            model_name: String::new(),
            system_prompt_preset: DEFAULT_PRESET.to_string(),
            temperature: 0.25,
        }
    }
}

/// Model metadata returned by `GET {base_url}/models`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiModelInfo {
    pub id: String,
    pub owned_by: Option<String>,
}

/// Result of `test_ai_connection`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub models_count: usize,
    pub models: Vec<AiModelInfo>,
    pub message: String,
}

/// Persisted AI summary record stored per meetup project in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummaryRecord {
    pub project_id: String,
    pub model_name: String,
    pub preset: String,
    pub include_extra_passes: bool,
    pub custom_instructions: Option<String>,
    pub content_md: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Streaming summarization events pushed over `tauri::ipc::Channel<SummaryEvent>`.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SummaryEvent {
    Started {
        project_id: String,
        model_name: String,
    },
    Delta {
        project_id: String,
        chunk: String,
    },
    Completed {
        project_id: String,
        summary: ProjectSummaryRecord,
    },
    Cancelled {
        project_id: String,
    },
    Failed {
        project_id: String,
        message: String,
    },
}

/// Build a reusable `reqwest::Client` tuned for local and cloud OpenAI-compatible endpoints.
///
/// # Errors
/// Returns [`MeetupError::Ai`] if the HTTP client cannot be initialized.
pub fn build_http_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent("meetup-desktop/0.1")
        .build()
        .map_err(|e| MeetupError::Ai(format!("не удалось создать HTTP-клиент: {e}")))
}

/// Normalize an OpenAI-compatible `base_url`, trimming whitespace and trailing slashes.
///
/// # Errors
/// Returns [`MeetupError::InvalidInput`] if empty or missing an `http://` / `https://` scheme.
pub fn normalize_base_url(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(MeetupError::InvalidInput(
            "укажите адрес сервера AI (base URL)".to_string(),
        ));
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(MeetupError::InvalidInput(
            "адрес сервера AI должен начинаться с http:// или https://".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Attach `Authorization: Bearer <key>` ONLY when `api_key` has non-whitespace content.
/// When empty or whitespace, the `Authorization` header is omitted completely so local servers
/// (`127.0.0.1`, `localhost`, Ollama, llama-server, LM Studio, vLLM) work without auth errors.
pub fn apply_optional_auth(
    request: reqwest::RequestBuilder,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        request
    } else {
        request.bearer_auth(trimmed)
    }
}

/// Query `GET {base_url}/models` using optional bearer authentication.
///
/// # Errors
/// Returns [`MeetupError::Ai`] or [`MeetupError::InvalidInput`] on connection/API errors.
pub async fn fetch_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> AppResult<Vec<AiModelInfo>> {
    let base = normalize_base_url(base_url)?;
    let url = format!("{base}/models");

    let req = apply_optional_auth(client.get(&url), api_key);
    let response = req
        .send()
        .await
        .map_err(|e| MeetupError::Ai(format!("не удалось подключиться к {url}: {e}")))?;

    let status = response.status();
    if !status.is_success() {
        let body = read_bounded_text(response).await;
        let detail = extract_api_error_detail(&body);
        return Err(MeetupError::Ai(format!(
            "сервер вернул статус {status}: {detail}"
        )));
    }

    let body = response
        .text()
        .await
        .map_err(|e| MeetupError::Ai(format!("ошибка чтения списка моделей: {e}")))?;
    parse_models_payload(&body)
}

/// Test connectivity to an OpenAI-compatible server via `GET {base_url}/models`.
///
/// # Errors
/// Returns [`MeetupError::Ai`] or [`MeetupError::InvalidInput`] if the endpoint is unreachable.
pub async fn test_connection(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model_name: Option<&str>,
) -> AppResult<ConnectionTestResult> {
    let started = Instant::now();
    let models = fetch_models(client, base_url, api_key).await?;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let models_count = models.len();

    let requested = model_name.map(str::trim).filter(|m| !m.is_empty());
    let message = if let Some(target) = requested {
        if models.iter().any(|m| m.id == target) {
            format!("подключено · модель «{target}» доступна (всего {models_count})")
        } else {
            format!("подключено · найдено моделей: {models_count}, но «{target}» не в списке")
        }
    } else if models_count == 0 {
        "подключено · сервер ответил, список моделей пуст".to_string()
    } else {
        format!("подключено · доступно моделей: {models_count}")
    };

    Ok(ConnectionTestResult {
        ok: true,
        latency_ms,
        models_count,
        models,
        message,
    })
}

/// Build the Russian system and user prompts for vocabulary-aware meeting summarization.
#[must_use]
pub fn build_summarization_prompts(
    detail: &ProjectDetail,
    passes: &[TranscriptPass],
    vocab: &[VocabEntry],
    include_extra_passes: bool,
    preset: &str,
    custom_instructions: Option<&str>,
) -> (String, String) {
    let use_multipass = include_extra_passes && !passes.is_empty();
    let system_prompt = build_system_prompt(preset, !vocab.is_empty(), use_multipass);
    let user_prompt = build_user_prompt(detail, passes, vocab, use_multipass, custom_instructions);
    (system_prompt, user_prompt)
}

fn build_system_prompt(preset: &str, has_vocab: bool, use_multipass: bool) -> String {
    let style_focus = match preset.trim() {
        "executive_brief" => {
            "Стиль: максимально сжатый управленческий конспект — фокус на выводах, рисках, решениях и ответственных."
        }
        "technical_deep_dive" => {
            "Стиль: подробный инженерный разбор — сохраняй архитектурные детали, названия сервисов, библиотек, метрики и технические компромиссы."
        }
        "action_focused" => {
            "Стиль: акцент на договорённостях и задачах — вытаскивай все поручения, зависимости и открытые вопросы."
        }
        "meetup_standard" | "" => {
            "Стиль: сбалансированный структурированный конспект митапа — ясный, точный и удобный для быстрого чтения командой."
        }
        custom_text => custom_text,
    };

    let mut out = String::with_capacity(1400);
    out.push_str(
        "Ты — точный технический аналитик и редактор рабочих встреч.\n\
         Твоя задача — составить достоверный структурированный конспект на русском языке исключительно по предоставленной расшифровке.\n\
         Не выдумывай факты, числа, сроки или имена, которых нет в тексте.\n\n",
    );

    let _ = writeln!(out, "{style_focus}\n");

    if has_vocab {
        out.push_str(
            "ПРАВИЛО СЛОВАРЯ ТЕРМИНОВ (ОБЯЗАТЕЛЬНО):\n\
             - В пользовательском сообщении приложен «Словарь терминов» с каноническими написаниями и разговорными/фонетическими искажениями ASR.\n\
             - Строго используй канонические термины (например, `Kubernetes`, `ClickHouse`, `Tokio`, `Orukeet`) вместо искажённых русских транслитераций.\n\
             - Исправляй очевидный фонетический дрейф ASR, опираясь на контекст и словарь.\n\n",
        );
    }

    if use_multipass {
        out.push_str(
            "ПРАВИЛО МУЛЬТИПРОХОДНОГО СОПОСТАВЛЕНИЯ (ОБЯЗАТЕЛЬНО):\n\
             - Расшифровка содержит несколько прогонов распознавания (прогон 1 — основной, прогоны 2..N — дополнительные с другими параметрами декодера и VAD), выровненных по временным окнам.\n\
             - Перед составлением итогов сопоставь расхождения между прогонами в каждом окне: восстанови пропущенные тихие реплики, устрани оговорки и выбери наиболее связную и терминологически точную формулировку.\n\n",
        );
    }

    out.push_str(
        "ОБЯЗАТЕЛЬНАЯ СТРУКТУРА ОТВЕТА (Markdown, строго эти 4 раздела на русском языке):\n\
         ## краткое резюме\n\
         3–6 ёмких предложений о сути встречи, ключевых темах и главном итоге.\n\n\
         ## ключевые темы и тезисы\n\
         Список обсуждённых тем и аргументов; каждый тезис или подтема должна содержать таймкод в формате `[MM:SS]` (или `[HH:MM:SS]`) из расшифровки.\n\n\
         ## решения и договорённости\n\
         Чёткий перечень принятых решений и согласованных выводов (с таймкодами, если применимо). Если явных решений не принималось, прямо укажи это.\n\n\
         ## задачи (action items)\n\
         Сгруппируй конкретные задачи по именам спикеров в формате:\n\
         ### <Имя спикера>\n\
         - [MM:SS] <формулировка задачи / следующего шага>\n\
         Если по конкретному спикеру или по всей встрече явных задач нет, честно укажи это.",
    );

    out
}

fn build_user_prompt(
    detail: &ProjectDetail,
    passes: &[TranscriptPass],
    vocab: &[VocabEntry],
    use_multipass: bool,
    custom_instructions: Option<&str>,
) -> String {
    let mut speaker_names: HashMap<i32, &str> = HashMap::with_capacity(detail.speakers.len());
    for spk in &detail.speakers {
        speaker_names.insert(spk.speaker_id, spk.display_name.as_str());
    }

    let mut out = String::with_capacity(detail.segments.len() * 120 + 1024);
    let _ = writeln!(out, "# Встреча: {}", detail.summary.title);
    let _ = writeln!(
        out,
        "Длительность: {}",
        format_short_time(detail.summary.duration_ms)
    );

    if !detail.speakers.is_empty() {
        out.push_str("Участники (спикеры): ");
        for (idx, spk) in detail.speakers.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&spk.display_name);
        }
        out.push('\n');
    }
    out.push('\n');

    if !vocab.is_empty() {
        out.push_str("## Словарь терминов (используй точное каноническое написание)\n");
        for entry in vocab {
            let canonical = entry.canonical.trim();
            if canonical.is_empty() {
                continue;
            }
            if entry.aliases.is_empty() {
                let _ = writeln!(out, "- {canonical}");
            } else {
                let _ = writeln!(
                    out,
                    "- {canonical} (возможные искажения речи: {})",
                    entry.aliases.join(", ")
                );
            }
        }
        out.push('\n');
    }

    if let Some(extra) = custom_instructions.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = writeln!(out, "## Дополнительные инструкции пользователя\n{extra}\n");
    }

    if use_multipass {
        out.push_str("## Мультипроходная расшифровка (выровнена по временным окнам)\n\n");
        out.push_str(&render_aligned_multipass_sections(
            &detail.segments,
            passes,
            &detail.speakers,
        ));
    } else {
        out.push_str("## Расшифровка встречи\n\n");
        for seg in &detail.segments {
            let label = speaker_label_for(seg.speaker_id, &speaker_names);
            let _ = writeln!(
                out,
                "[{}] {}: {}",
                format_short_time(seg.start_ms),
                label,
                seg.text
            );
        }
    }

    out
}

fn speaker_label_for<'a>(
    speaker_id: i32,
    names: &'a HashMap<i32, &'a str>,
) -> std::borrow::Cow<'a, str> {
    if let Some(&name) = names.get(&speaker_id) {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(format!("спикер {speaker_id}"))
    }
}

/// Stream a chat completion (`POST {base_url}/chat/completions`, `stream: true`), parse SSE `data:`
/// chunks in real time, emit [`SummaryEvent`] deltas, and persist the final summary to SQLite.
///
/// # Errors
/// Returns [`MeetupError::Cancelled`] on cancellation or [`MeetupError::Ai`] on network/API errors.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
pub async fn summarize_project_streaming<F>(
    client: &reqwest::Client,
    storage: &Storage,
    settings: &AiSettings,
    detail: &ProjectDetail,
    passes: &[TranscriptPass],
    vocab: &[VocabEntry],
    include_extra_passes: bool,
    custom_instructions: Option<&str>,
    cancel: &CancellationToken,
    mut on_event: F,
) -> AppResult<ProjectSummaryRecord>
where
    F: FnMut(SummaryEvent),
{
    let base = normalize_base_url(&settings.base_url)?;
    let model_name = settings.model_name.trim();
    if model_name.is_empty() {
        return Err(MeetupError::InvalidInput(
            "укажите или выберите модель AI в настройках".to_string(),
        ));
    }
    if detail.segments.is_empty() {
        return Err(MeetupError::InvalidInput(
            "в проекте пока нет расшифровки для суммаризации".to_string(),
        ));
    }

    let (system_prompt, user_prompt) = build_summarization_prompts(
        detail,
        passes,
        vocab,
        include_extra_passes,
        &settings.system_prompt_preset,
        custom_instructions,
    );

    let url = format!("{base}/chat/completions");
    let temperature = if settings.temperature.is_finite() {
        settings.temperature.clamp(0.0, 2.0)
    } else {
        0.25
    };

    let payload = json!({
        "model": model_name,
        "temperature": temperature,
        "stream": true,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt },
        ]
    });

    let body_bytes = serde_json::to_vec(&payload)?;
    let req = apply_optional_auth(
        client
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body_bytes),
        &settings.api_key,
    );
    let response = tokio::select! {
        () = cancel.cancelled() => {
            on_event(SummaryEvent::Cancelled {
                project_id: detail.summary.id.clone(),
            });
            return Err(MeetupError::Cancelled);
        }
        res = req.send() => {
            res.map_err(|e| MeetupError::Ai(format!("не удалось отправить запрос к {url}: {e}")))?
        }
    };

    let status = response.status();
    if !status.is_success() {
        let body = read_bounded_text(response).await;
        let detail_msg = extract_api_error_detail(&body);
        return Err(MeetupError::Ai(format!(
            "сервер AI вернул статус {status}: {detail_msg}"
        )));
    }

    on_event(SummaryEvent::Started {
        project_id: detail.summary.id.clone(),
        model_name: model_name.to_string(),
    });

    let content_md =
        consume_sse_stream(response, &detail.summary.id, cancel, &mut on_event).await?;

    if content_md.trim().is_empty() {
        return Err(MeetupError::Ai("модель вернула пустой ответ".to_string()));
    }

    let now = Utc::now().timestamp();
    let record = ProjectSummaryRecord {
        project_id: detail.summary.id.clone(),
        model_name: model_name.to_string(),
        preset: settings.system_prompt_preset.clone(),
        include_extra_passes: include_extra_passes && !passes.is_empty(),
        custom_instructions: custom_instructions
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        content_md,
        created_at: now,
        updated_at: now,
    };

    let store = storage.clone();
    let record_to_save = record.clone();
    let saved = tokio::task::spawn_blocking(move || store.save_project_summary(&record_to_save))
        .await
        .map_err(|e| MeetupError::Ai(format!("ошибка сохранения резюме: {e}")))??;

    on_event(SummaryEvent::Completed {
        project_id: detail.summary.id.clone(),
        summary: saved.clone(),
    });

    Ok(saved)
}

async fn consume_sse_stream<F>(
    response: reqwest::Response,
    project_id: &str,
    cancel: &CancellationToken,
    on_event: &mut F,
) -> AppResult<String>
where
    F: FnMut(SummaryEvent),
{
    let mut content_md = String::with_capacity(4096);
    let mut sse_parser = SseStreamParser::default();
    let mut stream = response.bytes_stream();

    loop {
        let next_chunk = tokio::select! {
            () = cancel.cancelled() => {
                on_event(SummaryEvent::Cancelled {
                    project_id: project_id.to_string(),
                });
                return Err(MeetupError::Cancelled);
            }
            item = stream.next() => item,
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };

        let bytes = chunk_res.map_err(|e| MeetupError::Ai(format!("ошибка потока AI: {e}")))?;
        for delta in sse_parser.push_bytes(&bytes)? {
            if !delta.is_empty() {
                content_md.push_str(&delta);
                on_event(SummaryEvent::Delta {
                    project_id: project_id.to_string(),
                    chunk: delta,
                });
            }
        }
        if sse_parser.is_done() {
            break;
        }
    }

    for delta in sse_parser.finish()? {
        if !delta.is_empty() {
            content_md.push_str(&delta);
            on_event(SummaryEvent::Delta {
                project_id: project_id.to_string(),
                chunk: delta,
            });
        }
    }

    if cancel.is_cancelled() {
        on_event(SummaryEvent::Cancelled {
            project_id: project_id.to_string(),
        });
        return Err(MeetupError::Cancelled);
    }

    Ok(content_md)
}

/// Incremental SSE (`data: ...`) parser tolerant of arbitrary TCP chunk boundaries and UTF-8 splits.
#[derive(Default)]
struct SseStreamParser {
    byte_buf: Vec<u8>,
    done: bool,
}

impl SseStreamParser {
    const fn is_done(&self) -> bool {
        self.done
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> AppResult<Vec<String>> {
        self.byte_buf.extend_from_slice(bytes);
        let mut out = Vec::new();

        while let Some(pos) = self.byte_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.byte_buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            if let Some(delta) = self.process_line(&line)? {
                out.push(delta);
            }
            if self.done {
                break;
            }
        }

        Ok(out)
    }

    fn finish(&mut self) -> AppResult<Vec<String>> {
        if self.done || self.byte_buf.is_empty() {
            self.byte_buf.clear();
            return Ok(Vec::new());
        }
        let tail = std::mem::take(&mut self.byte_buf);
        let line = String::from_utf8_lossy(&tail);
        let res = self.process_line(&line)?;
        Ok(res.into_iter().collect())
    }

    fn process_line(&mut self, raw_line: &str) -> AppResult<Option<String>> {
        let line = raw_line.trim_end_matches(['\r', '\n']).trim();
        if line.is_empty() || line.starts_with(':') {
            return Ok(None);
        }

        let Some(rest) = line.strip_prefix("data:") else {
            return Ok(None);
        };
        let payload = rest.trim();
        if payload.is_empty() {
            return Ok(None);
        }
        if payload == "[DONE]" {
            self.done = true;
            return Ok(None);
        }

        let val: Value = serde_json::from_str(payload)
            .map_err(|e| MeetupError::Ai(format!("некорректный SSE JSON от сервера AI: {e}")))?;

        if let Some(err_msg) = val
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(Value::as_str)
        {
            return Err(MeetupError::Ai(err_msg.to_string()));
        }

        let delta = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|choice| {
                choice
                    .get("delta")
                    .and_then(|d| d.get("content"))
                    .and_then(Value::as_str)
                    .or_else(|| {
                        choice
                            .get("message")
                            .and_then(|m| m.get("content"))
                            .and_then(Value::as_str)
                    })
            })
            .map(str::to_string);

        Ok(delta)
    }
}

fn parse_models_payload(body: &str) -> AppResult<Vec<AiModelInfo>> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| MeetupError::Ai(format!("некорректный JSON ответа /models: {e}")))?;

    let items = val
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| val.get("models").and_then(Value::as_array))
        .or_else(|| val.as_array())
        .ok_or_else(|| {
            MeetupError::Ai("ответ /models не содержит списка моделей (data)".to_string())
        })?;

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(id_str) = item.as_str() {
            if !id_str.trim().is_empty() {
                out.push(AiModelInfo {
                    id: id_str.to_string(),
                    owned_by: None,
                });
            }
            continue;
        }
        let id = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let owned_by = item
            .get("owned_by")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if !out.iter().any(|existing: &AiModelInfo| existing.id == id) {
            out.push(AiModelInfo {
                id: id.to_string(),
                owned_by,
            });
        }
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

async fn read_bounded_text(response: reqwest::Response) -> String {
    let mut stream = response.bytes_stream();
    let mut buf = Vec::new();
    while let Some(Ok(chunk)) = stream.next().await {
        let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn extract_api_error_detail(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "пустой ответ сервера".to_string();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(Value::as_str)
        {
            return msg.to_string();
        }
        if let Some(msg) = val.get("message").and_then(Value::as_str) {
            return msg.to_string();
        }
    }
    trimmed.chars().take(240).collect()
}

fn format_short_time(ms: i64) -> String {
    let clamped = ms.max(0);
    let hours = clamped / 3_600_000;
    let minutes = (clamped % 3_600_000) / 60_000;
    let seconds = (clamped % 60_000) / 1_000;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diarization::DialogueSegment;
    use crate::storage::{ProjectSummary, SpeakerMeta};

    #[test]
    fn normalizes_base_url_and_omits_auth_when_key_empty() -> Result<(), Box<dyn std::error::Error>>
    {
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434/v1///")?,
            "http://127.0.0.1:11434/v1"
        );
        assert!(normalize_base_url("   ").is_err());
        assert!(normalize_base_url("localhost:11434").is_err());

        let client = build_http_client()?;
        let req_no_key =
            apply_optional_auth(client.get("http://127.0.0.1:11434/v1/models"), "   ").build()?;
        assert!(req_no_key
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .is_none());

        let req_with_key =
            apply_optional_auth(client.get("https://api.openai.com/v1/models"), " sk-test ")
                .build()?;
        assert_eq!(
            req_with_key
                .headers()
                .get(reqwest::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
            Some("Bearer sk-test")
        );
        Ok(())
    }

    #[test]
    fn parses_openai_and_local_models_payloads() -> Result<(), Box<dyn std::error::Error>> {
        let json = r#"{"object":"list","data":[{"id":"qwen2.5:14b","owned_by":"ollama"},{"id":"llama3.1:8b"}]}"#;
        let models = parse_models_payload(json)?;
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "llama3.1:8b");
        assert_eq!(models[1].id, "qwen2.5:14b");
        assert_eq!(models[1].owned_by.as_deref(), Some("ollama"));
        Ok(())
    }

    #[test]
    fn sse_parser_handles_split_utf8_and_crlf_chunks() -> Result<(), Box<dyn std::error::Error>> {
        let stream_payload = concat!(
            ": keep-alive\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Привет, \"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"мир!\"}}]}\n",
            "data: [DONE]\n"
        );
        let bytes = stream_payload.as_bytes();
        // Split deliberately inside multi-byte Cyrillic UTF-8 character and mid-JSON.
        let mut parser = SseStreamParser::default();
        let mut collected = String::new();
        for chunk in bytes.chunks(7) {
            for delta in parser.push_bytes(chunk)? {
                collected.push_str(&delta);
            }
        }
        for delta in parser.finish()? {
            collected.push_str(&delta);
        }
        assert!(parser.is_done());
        assert_eq!(collected, "Привет, мир!");
        Ok(())
    }

    #[test]
    fn prompts_inject_vocabulary_multipass_and_russian_sections() {
        let detail = ProjectDetail {
            summary: ProjectSummary {
                id: "p1".to_string(),
                title: "Архитектура сервиса".to_string(),
                media_path: "call.mp4".to_string(),
                duration_ms: 95_000,
                language: Some("ru".to_string()),
                model_name: Some("orukeet-Q8_0.gguf".to_string()),
                device_label: Some("Vulkan".to_string()),
                segment_count: 1,
                speaker_count: 1,
                extra_pass_count: 1,
                has_ai_summary: false,
                created_at: 0,
                updated_at: 0,
            },
            speakers: vec![SpeakerMeta {
                speaker_id: 1,
                display_name: "Егор".to_string(),
                color_index: 0,
            }],
            segments: vec![DialogueSegment {
                id: "s1".to_string(),
                speaker_id: 1,
                start_ms: 5_000,
                end_ms: 9_000,
                text: "Мы перенесли ClickHouse в Kubernetes.".to_string(),
                words: vec![],
            }],
            passes: vec![],
            ai_summary: None,
        };
        let passes = vec![TranscriptPass {
            id: "pass-2".to_string(),
            project_id: "p1".to_string(),
            pass_number: 2,
            label: "beam + усиленный словарь".to_string(),
            params_summary: "BeamSearch, vocab=0.90".to_string(),
            segments: vec![DialogueSegment {
                id: "s2".to_string(),
                speaker_id: 1,
                start_ms: 5_000,
                end_ms: 9_000,
                text: "Мы перенесли ClickHouse в Kubernetes кластер.".to_string(),
                words: vec![],
            }],
            created_at: 0,
        }];
        let vocab = vec![VocabEntry {
            canonical: "ClickHouse".to_string(),
            aliases: vec!["кликхаус".to_string()],
        }];

        let (sys, usr) = build_summarization_prompts(
            &detail,
            &passes,
            &vocab,
            true,
            "meetup_standard",
            Some("Выдели риски миграции"),
        );

        assert!(sys.contains("## краткое резюме"));
        assert!(sys.contains("## ключевые темы и тезисы"));
        assert!(sys.contains("## решения и договорённости"));
        assert!(sys.contains("## задачи (action items)"));
        assert!(sys.contains("СЛОВАРЯ ТЕРМИНОВ"));
        assert!(sys.contains("МУЛЬТИПРОХОДНОГО СОПОСТАВЛЕНИЯ"));
        assert!(usr.contains("ClickHouse (возможные искажения речи: кликхаус)"));
        assert!(usr.contains("Выдели риски миграции"));
        assert!(usr.contains("прогон 1"));
        assert!(usr.contains("прогон 2"));
    }
}
