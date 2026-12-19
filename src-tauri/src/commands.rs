// Tauri `#[tauri::command]` handlers require owned parameter types (`State<'_, AppState>`, `String`)
// and return `CmdResult<T>` across IPC boundaries.
#![allow(clippy::missing_errors_doc, clippy::needless_pass_by_value)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::State;
use tokio_util::sync::CancellationToken;
use transcribe_cpp::CancelToken as NativeCancelToken;

use crate::ai::{
    self, AiModelInfo, AiSettings, ConnectionTestResult, ProjectSummaryRecord, SummaryEvent,
};
use crate::diarization::{DialogueSegment, SpeakerInterval};
use crate::engine::{
    EngineHandle, MultiPassEvent, MultiPassJob, TranscribeEvent, TranscribeJob, MAX_EXTRA_PASSES,
};
use crate::error::{AppResult, CmdResult, CommandError, MeetupError};
use crate::export::{
    export_project, export_speaker_transcript, export_summary_text, render_multipass_bundle,
    write_multipass_bundle, ExportFormat, SummaryExportFormat,
};
use crate::hardware::{self, HardwareSummary};
use crate::media::{self, FfmpegStatus};
use crate::models::downloader::{self, DownloadEvent};
use crate::models::gguf::ModelRole;
use crate::models::{self, CatalogModel, ScannedModel};
use crate::storage::{
    AppSettings, ProjectBookmark, ProjectDetail, ProjectSummary, SearchHit, Storage,
    TimedWordCorrection,
};
use crate::vocabulary::{self, VocabEntry, VocabProfile};

/// Active cancellation handles for an in-flight transcription pipeline.
#[derive(Clone)]
struct ActiveTranscription {
    async_cancel: CancellationToken,
    native_cancel: NativeCancelToken,
}

/// Shared Tauri application state.
pub struct AppState {
    pub storage: Storage,
    pub engine: EngineHandle,
    pub http_client: reqwest::Client,
    active_job: Mutex<Option<ActiveTranscription>>,
    active_summary: Mutex<Option<CancellationToken>>,
    active_downloads: Mutex<HashMap<String, CancellationToken>>,
}

impl AppState {
    /// Construct shared application state with a reusable HTTP client.
    ///
    /// # Errors
    /// Returns an error if the HTTP client cannot be initialized.
    pub fn try_new(storage: Storage, engine: EngineHandle) -> AppResult<Self> {
        let http_client = ai::build_http_client()?;
        Ok(Self {
            storage,
            engine,
            http_client,
            active_job: Mutex::new(None),
            active_summary: Mutex::new(None),
            active_downloads: Mutex::new(HashMap::new()),
        })
    }

    fn set_active_job(&self, job: Option<ActiveTranscription>) {
        let mut guard = self
            .active_job
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = job;
    }

    fn begin_active_job(&self, job: ActiveTranscription) {
        let previous = self
            .active_job
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(job);
        if let Some(previous) = previous {
            previous.async_cancel.cancel();
            previous.native_cancel.cancel();
        }
    }

    fn cancel_active_job(&self) -> bool {
        let guard = self
            .active_job
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ref active) = *guard {
            active.async_cancel.cancel();
            active.native_cancel.cancel();
            true
        } else {
            false
        }
    }

    fn set_active_summary(&self, token: Option<CancellationToken>) {
        let mut guard = self
            .active_summary
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = token;
    }

    fn cancel_active_summary(&self) -> bool {
        let guard = self
            .active_summary
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ref tok) = *guard {
            tok.cancel();
            true
        } else {
            false
        }
    }

    fn register_download(&self, model_id: &str, token: CancellationToken) {
        let mut guard = self
            .active_downloads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(model_id.to_string(), token);
    }

    fn remove_download(&self, model_id: &str) {
        let mut guard = self
            .active_downloads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(model_id);
    }

    fn cancel_download_token(&self, model_id: &str) -> bool {
        let guard = self
            .active_downloads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tok) = guard.get(model_id) {
            tok.cancel();
            true
        } else {
            false
        }
    }
}

/// Initial state payload loaded by the frontend on startup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub settings: AppSettings,
    pub ai_settings: AiSettings,
    pub hardware: HardwareSummary,
    pub ffmpeg: FfmpegStatus,
    pub models: Vec<ScannedModel>,
    pub catalog: Vec<CatalogModel>,
    pub projects: Vec<ProjectSummary>,
    pub vocab_profiles: Vec<VocabProfile>,
}

/// Response returned immediately when a meetup transcription starts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartTranscriptionResponse {
    pub project: ProjectSummary,
}

/// Generated unified `<meetup_name>.multipass.md` bundle info.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MultipassBundleInfo {
    pub bundle_path: String,
    pub content: String,
}

#[tauri::command]
pub async fn get_bootstrap_state(state: State<'_, AppState>) -> CmdResult<BootstrapState> {
    let storage = state.storage.clone();
    let mut bootstrap =
        tokio::task::spawn_blocking(move || -> Result<BootstrapState, MeetupError> {
            let settings = storage.load_settings()?;
            let ai_settings = storage.load_ai_settings()?;
            let hardware = hardware::discover_hardware();
            let ffmpeg = FfmpegStatus::default();
            let models = models::scan_models_dir(&settings.models_dir).unwrap_or_default();
            let catalog = models::builtin_catalog();
            let projects = storage.list_projects()?;
            let vocab_profiles = storage.list_vocab_profiles()?;

            Ok(BootstrapState {
                settings,
                ai_settings,
                hardware,
                ffmpeg,
                models,
                catalog,
                projects,
                vocab_profiles,
            })
        })
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;
    bootstrap.ffmpeg = media::detect_ffmpeg(bootstrap.settings.ffmpeg_path.as_deref()).await;
    Ok(bootstrap)
}

#[tauri::command]
pub async fn refresh_hardware() -> CmdResult<HardwareSummary> {
    tokio::task::spawn_blocking(hardware::discover_hardware)
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))
}

#[tauri::command]
pub async fn check_ffmpeg(custom_path: Option<String>) -> FfmpegStatus {
    media::detect_ffmpeg(custom_path.as_deref()).await
}

#[tauri::command]
pub async fn scan_models(
    state: State<'_, AppState>,
    dir_override: Option<String>,
) -> CmdResult<Vec<ScannedModel>> {
    let target_dir = if let Some(dir) = dir_override {
        dir
    } else {
        state
            .storage
            .load_settings()
            .map_err(CommandError::from)?
            .models_dir
    };

    tokio::task::spawn_blocking(move || models::scan_models_dir(&target_dir))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> CmdResult<AppSettings> {
    let storage = state.storage.clone();
    let saved = settings.clone();
    tokio::task::spawn_blocking(move || storage.save_settings(&saved))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;

    // Ensure models directory exists whenever changed.
    if !settings.models_dir.trim().is_empty() {
        let _ = tokio::fs::create_dir_all(&settings.models_dir).await;
    }

    Ok(settings)
}

#[tauri::command]
pub fn unload_models(state: State<'_, AppState>) {
    state.engine.unload_models();
}

#[tauri::command]
pub async fn download_model(
    state: State<'_, AppState>,
    model_id: String,
    channel: Channel<DownloadEvent>,
) -> CmdResult<String> {
    let catalog = models::builtin_catalog();
    let entry = catalog
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| CommandError::new("not_found", "модель не найдена в каталоге"))?;

    let settings = state.storage.load_settings().map_err(CommandError::from)?;
    let dest_dir = PathBuf::from(&settings.models_dir);
    let cancel = CancellationToken::new();
    state.register_download(&model_id, cancel.clone());

    let result = downloader::download_catalog_model(&entry, &dest_dir, cancel, |ev| {
        let _ = channel.send(ev);
    })
    .await;

    state.remove_download(&model_id);

    match result {
        Ok(path) => Ok(path.to_string_lossy().into_owned()),
        Err(MeetupError::Cancelled) => Err(CommandError::from(MeetupError::Cancelled)),
        Err(err) => {
            let _ = channel.send(DownloadEvent::Failed {
                model_id,
                message: err.to_string(),
            });
            Err(CommandError::from(err))
        }
    }
}

#[must_use]
#[tauri::command]
pub fn cancel_download(state: State<'_, AppState>, model_id: String) -> bool {
    state.cancel_download_token(&model_id)
}

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> CmdResult<Vec<ProjectSummary>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.list_projects())
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn get_project(
    state: State<'_, AppState>,
    project_id: String,
) -> CmdResult<Option<ProjectDetail>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.get_project(&project_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn rename_project(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.rename_project(&project_id, &title))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn check_project_recording(
    state: State<'_, AppState>,
    project_id: String,
    expected_path: String,
) -> CmdResult<Option<bool>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || -> AppResult<Option<bool>> {
        Ok(storage
            .project_media_path(&project_id)?
            .filter(|path| path == &expected_path)
            .map(|path| media::validate_relinked_media(Path::new(&path)).is_ok()))
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn relink_project_media(
    state: State<'_, AppState>,
    project_id: String,
    expected_path: String,
    new_path: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        media::validate_relinked_media(Path::new(&new_path))?;
        storage.relink_project_media(&project_id, &expected_path, &new_path)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn delete_project(state: State<'_, AppState>, project_id: String) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.delete_project(&project_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn get_playback_position(
    state: State<'_, AppState>,
    project_id: String,
) -> CmdResult<Option<i64>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.get_playback_position(&project_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn save_playback_position(
    state: State<'_, AppState>,
    project_id: String,
    position_ms: i64,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.save_playback_position(&project_id, position_ms))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn list_project_pins(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.list_project_pins())
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn set_project_pin(
    state: State<'_, AppState>,
    project_id: String,
    pinned: bool,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.set_project_pin(&project_id, pinned))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn list_project_bookmarks(
    state: State<'_, AppState>,
    project_id: String,
) -> CmdResult<Vec<ProjectBookmark>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.list_project_bookmarks(&project_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn set_project_bookmark(
    state: State<'_, AppState>,
    project_id: String,
    position_ms: i64,
    bookmarked: bool,
) -> CmdResult<Vec<ProjectBookmark>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        storage.set_project_bookmark(&project_id, position_ms, bookmarked)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn label_project_bookmark(
    state: State<'_, AppState>,
    project_id: String,
    position_ms: i64,
    label: String,
) -> CmdResult<Vec<ProjectBookmark>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        storage.label_project_bookmark(&project_id, position_ms, &label)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn rename_speaker(
    state: State<'_, AppState>,
    project_id: String,
    speaker_id: i32,
    display_name: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        storage.rename_speaker(&project_id, speaker_id, &display_name)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn reassign_segment_speaker(
    state: State<'_, AppState>,
    project_id: String,
    segment_id: String,
    expected_speaker_id: i32,
    speaker_id: i32,
) -> CmdResult<DialogueSegment> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        storage.reassign_segment_speaker(&project_id, &segment_id, expected_speaker_id, speaker_id)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn correct_timed_word(
    state: State<'_, AppState>,
    project_id: String,
    correction: TimedWordCorrection,
) -> CmdResult<DialogueSegment> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.correct_timed_word(&project_id, &correction))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn search_transcripts(
    state: State<'_, AppState>,
    query: String,
) -> CmdResult<Vec<SearchHit>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.search_transcripts(&query, 50))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn list_vocab_profiles(state: State<'_, AppState>) -> CmdResult<Vec<VocabProfile>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.list_vocab_profiles())
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn upsert_vocab_profile(
    state: State<'_, AppState>,
    profile: VocabProfile,
) -> CmdResult<VocabProfile> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.upsert_vocab_profile(&profile))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn delete_vocab_profile(state: State<'_, AppState>, profile_id: String) -> CmdResult<()> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.delete_vocab_profile(&profile_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn import_vocab_file(path: String) -> CmdResult<Vec<VocabEntry>> {
    let is_json = Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let content = tokio::fs::read_to_string(&path)
        .await
        .map_err(MeetupError::from)
        .map_err(CommandError::from)?;
    vocabulary::import_entries(&content, is_json).map_err(CommandError::from)
}

#[tauri::command]
pub async fn export_vocab_file(
    state: State<'_, AppState>,
    profile_id: String,
    dest_path: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    let pid = profile_id.clone();
    let profiles = tokio::task::spawn_blocking(move || storage.list_vocab_profiles())
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;

    let profile = profiles
        .into_iter()
        .find(|p| p.id == pid)
        .ok_or_else(|| CommandError::new("not_found", "профиль словаря не найден"))?;

    let is_json = Path::new(&dest_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));

    let content = if is_json {
        serde_json::to_string_pretty(&profile)
            .map_err(MeetupError::from)
            .map_err(CommandError::from)?
    } else {
        vocabulary::format_entries_to_text(&profile.entries)
    };

    tokio::fs::write(&dest_path, content)
        .await
        .map_err(MeetupError::from)
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn export_transcript(
    state: State<'_, AppState>,
    project_id: String,
    format: ExportFormat,
    dest_path: String,
    speaker_id: Option<i32>,
) -> CmdResult<()> {
    if speaker_id.is_some() && !format.supports_speaker_filter() {
        return Err(CommandError::new(
            "invalid_input",
            "отдельные реплики спикера можно сохранить в TXT, SRT или VTT",
        ));
    }
    let storage = state.storage.clone();
    let detail = tokio::task::spawn_blocking(move || storage.get_project(&project_id))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?
        .ok_or_else(|| CommandError::new("not_found", "проект не найден"))?;

    let rendered = match speaker_id {
        Some(id) => export_speaker_transcript(detail, id, format),
        None => export_project(&detail, format),
    }
    .map_err(CommandError::from)?;
    tokio::fs::write(&dest_path, rendered)
        .await
        .map_err(MeetupError::from)
        .map_err(CommandError::from)
}

fn check_transcription_cancellation(token: &CancellationToken) -> CmdResult<()> {
    if token.is_cancelled() {
        Err(CommandError::from(MeetupError::Cancelled))
    } else {
        Ok(())
    }
}

#[tauri::command]
#[allow(clippy::too_many_lines)]
pub async fn start_transcription(
    state: State<'_, AppState>,
    media_path: String,
    existing_project_id: Option<String>,
    new_project_title: Option<String>,
    channel: Channel<TranscribeEvent>,
) -> CmdResult<StartTranscriptionResponse> {
    let async_cancel = CancellationToken::new();
    let native_cancel = NativeCancelToken::new();
    state.begin_active_job(ActiveTranscription {
        async_cancel: async_cancel.clone(),
        native_cancel: native_cancel.clone(),
    });
    let _ = channel.send(TranscribeEvent::Stage {
        stage: "preparing_audio".to_string(),
        device_label: "FFmpeg".to_string(),
        notice: None,
    });

    let settings = state.storage.load_settings().map_err(CommandError::from)?;
    check_transcription_cancellation(&async_cancel)?;

    // 1. Verify FFmpeg availability.
    let ffmpeg_status = tokio::select! {
        biased;
        () = async_cancel.cancelled() => return Err(CommandError::from(MeetupError::Cancelled)),
        status = media::detect_ffmpeg(settings.ffmpeg_path.as_deref()) => status,
    };
    check_transcription_cancellation(&async_cancel)?;
    let ffmpeg_bin = ffmpeg_status.ffmpeg_path.ok_or_else(|| {
        CommandError::new(
            "ffmpeg_missing",
            "ffmpeg не найден — укажите путь в настройках или установите ffmpeg",
        )
    })?;

    // 2. Scan external models folder & resolve ASR / VAD / Diarize GGUF paths.
    let models_dir = settings.models_dir.clone();
    let scanned = tokio::task::spawn_blocking(move || models::scan_models_dir(&models_dir))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;

    check_transcription_cancellation(&async_cancel)?;
    let asr_model_path = models::find_model_by_role(
        &scanned,
        ModelRole::Asr,
        settings.active_asr_model.as_deref(),
    )
    .ok_or_else(|| {
        CommandError::new(
            "model_missing",
            "модель распознавания (.gguf) не найдена — скачайте Orukeet в настройках",
        )
    })?;

    let vad_model_path = models::find_model_by_role(
        &scanned,
        ModelRole::Vad,
        settings.active_vad_model.as_deref(),
    );
    let diarize_model_path = models::find_model_by_role(
        &scanned,
        ModelRole::Diarize,
        settings.active_diarize_model.as_deref(),
    );

    // 3. Probe media duration (fast non-blocking ffprobe call).
    let estimated_duration_ms = if let Some(ref probe_bin) = ffmpeg_status.ffprobe_path {
        tokio::select! {
            biased;
            () = async_cancel.cancelled() => return Err(CommandError::from(MeetupError::Cancelled)),
            duration = media::probe_duration_ms(probe_bin, &media_path) => duration.ok(),
        }
    } else {
        None
    };

    check_transcription_cancellation(&async_cancel)?;

    // 4. Create or reuse SQLite project record immediately so the workspace opens right away.
    let project = if let Some(pid) = existing_project_id {
        let storage = state.storage.clone();
        let maybe_existing = tokio::task::spawn_blocking(move || storage.get_project(&pid))
            .await
            .map_err(|e| CommandError::new("runtime", e.to_string()))?
            .map_err(CommandError::from)?;
        if let Some(detail) = maybe_existing {
            detail.summary
        } else {
            create_new_project(&state.storage, &media_path, estimated_duration_ms, None).await?
        }
    } else {
        create_new_project(
            &state.storage,
            &media_path,
            estimated_duration_ms,
            new_project_title.as_deref(),
        )
        .await?
    };

    check_transcription_cancellation(&async_cancel)?;

    // Load active meetup vocabulary entries from enabled profiles.
    let vocab_entries = {
        let storage = state.storage.clone();
        let profiles = tokio::task::spawn_blocking(move || storage.list_vocab_profiles())
            .await
            .map_err(|e| CommandError::new("runtime", e.to_string()))?
            .map_err(CommandError::from)?;
        vocabulary::collect_active_entries(&profiles)
    };

    // 5. Extract 16 kHz mono PCM via FFmpeg stdout pipe asynchronously.
    let _ = channel.send(TranscribeEvent::Stage {
        stage: "extracting_audio".to_string(),
        device_label: "FFmpeg".to_string(),
        notice: None,
    });

    let pcm = match media::extract_audio_pcm_16k(
        &ffmpeg_bin,
        &media_path,
        estimated_duration_ms,
        &async_cancel,
        |extracted_ms, total_ms| {
            #[allow(clippy::cast_precision_loss)]
            let pct = total_ms.map_or(20.0_f32, |tot| {
                if tot == 0 {
                    20.0
                } else {
                    ((extracted_ms as f32 / tot as f32) * 100.0).clamp(0.0, 99.0)
                }
            });
            let _ = channel.send(TranscribeEvent::Progress {
                stage: "extracting_audio".to_string(),
                percent: pct,
                speed_xrt: None,
                device_label: "FFmpeg".to_string(),
            });
        },
    )
    .await
    {
        Ok(samples) => samples,
        Err(MeetupError::Cancelled) => {
            let _ = channel.send(TranscribeEvent::Cancelled {
                project_id: project.id.clone(),
            });
            return Err(CommandError::from(MeetupError::Cancelled));
        }
        Err(err) => {
            let _ = channel.send(TranscribeEvent::Failed {
                project_id: project.id.clone(),
                message: err.to_string(),
            });
            return Err(CommandError::from(err));
        }
    };

    check_transcription_cancellation(&async_cancel)?;

    // 6. Hand PCM buffer to the dedicated OS GGML inference worker thread.
    let job = TranscribeJob {
        project_id: project.id.clone(),
        pcm,
        asr_model_path,
        vad_model_path,
        diarize_model_path,
        diarization_enabled: settings.diarization_enabled,
        speaker_count_hint: settings.speaker_count_hint,
        device_preference: settings.device_preference,
        cpu_threads: settings.cpu_threads,
        unload_vram_after_run: settings.unload_vram_after_run,
        language: settings.language,
        vad_threshold: settings.vad_threshold,
        decode_mode: settings.decode_mode,
        vocab_entries,
        vocab_boost_strength: settings.vocab_boost_strength,
        cancel_token: native_cancel,
        storage: state.storage.clone(),
        channel,
    };

    state.engine.submit(job).map_err(CommandError::from)?;

    Ok(StartTranscriptionResponse { project })
}

#[must_use]
#[tauri::command]
pub fn cancel_transcription(state: State<'_, AppState>) -> bool {
    state.cancel_active_job()
}

#[tauri::command]
pub async fn get_ai_settings(state: State<'_, AppState>) -> CmdResult<AiSettings> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || storage.load_ai_settings())
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn save_ai_settings(
    state: State<'_, AppState>,
    settings: AiSettings,
) -> CmdResult<AiSettings> {
    let storage = state.storage.clone();
    let saved = settings.clone();
    tokio::task::spawn_blocking(move || storage.save_ai_settings(&saved))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;
    Ok(settings)
}

#[tauri::command]
pub async fn fetch_ai_models(
    state: State<'_, AppState>,
    base_url: String,
    api_key: String,
) -> CmdResult<Vec<AiModelInfo>> {
    ai::fetch_models(&state.http_client, &base_url, &api_key)
        .await
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn test_ai_connection(
    state: State<'_, AppState>,
    base_url: String,
    api_key: String,
    model_name: Option<String>,
) -> CmdResult<ConnectionTestResult> {
    ai::test_connection(
        &state.http_client,
        &base_url,
        &api_key,
        model_name.as_deref(),
    )
    .await
    .map_err(CommandError::from)
}

#[tauri::command]
#[allow(clippy::too_many_lines)]
pub async fn run_additional_passes(
    state: State<'_, AppState>,
    project_id: String,
    extra_passes: u8,
    channel: Channel<MultiPassEvent>,
) -> CmdResult<()> {
    if !(1..=MAX_EXTRA_PASSES).contains(&extra_passes) {
        return Err(CommandError::new(
            "invalid_input",
            format!("число дополнительных прогонов должно быть от 1 до {MAX_EXTRA_PASSES}"),
        ));
    }

    let settings = state.storage.load_settings().map_err(CommandError::from)?;

    let detail = {
        let storage = state.storage.clone();
        let pid = project_id.clone();
        tokio::task::spawn_blocking(move || storage.get_project(&pid))
            .await
            .map_err(|e| CommandError::new("runtime", e.to_string()))?
            .map_err(CommandError::from)?
            .ok_or_else(|| CommandError::new("not_found", "проект не найден"))?
    };

    if detail.segments.is_empty() {
        return Err(CommandError::new(
            "invalid_input",
            "сначала выполните основную расшифровку (прогон 1)",
        ));
    }

    let models_dir = settings.models_dir.clone();
    let scanned = tokio::task::spawn_blocking(move || models::scan_models_dir(&models_dir))
        .await
        .map_err(|e| CommandError::new("runtime", e.to_string()))?
        .map_err(CommandError::from)?;

    let asr_model_path = models::find_model_by_role(
        &scanned,
        ModelRole::Asr,
        settings.active_asr_model.as_deref(),
    )
    .ok_or_else(|| {
        CommandError::new(
            "model_missing",
            "модель распознавания (.gguf) не найдена — скачайте Orukeet в настройках",
        )
    })?;

    let vad_model_path = models::find_model_by_role(
        &scanned,
        ModelRole::Vad,
        settings.active_vad_model.as_deref(),
    );

    let vocab_entries = {
        let storage = state.storage.clone();
        let profiles = tokio::task::spawn_blocking(move || storage.list_vocab_profiles())
            .await
            .map_err(|e| CommandError::new("runtime", e.to_string()))?
            .map_err(CommandError::from)?;
        vocabulary::collect_active_entries(&profiles)
    };

    // Cancel any previous run and register fresh cancellation tokens.
    let _ = state.cancel_active_job();
    let async_cancel = CancellationToken::new();
    let native_cancel = NativeCancelToken::new();
    state.set_active_job(Some(ActiveTranscription {
        async_cancel: async_cancel.clone(),
        native_cancel: native_cancel.clone(),
    }));

    let has_cached = state.engine.has_cached_audio(&project_id);
    let total_passes = 1 + extra_passes;

    let pcm = if has_cached {
        None
    } else {
        let ffmpeg_status = tokio::select! {
            biased;
            () = async_cancel.cancelled() => return Err(CommandError::from(MeetupError::Cancelled)),
            status = media::detect_ffmpeg(settings.ffmpeg_path.as_deref()) => status,
        };
        let ffmpeg_bin = ffmpeg_status.ffmpeg_path.ok_or_else(|| {
            CommandError::new(
                "ffmpeg_missing",
                "ffmpeg не найден — необходим для повторного чтения аудиопотока 16 кГц",
            )
        })?;

        let estimated_duration_ms = if detail.summary.duration_ms > 0 {
            u64::try_from(detail.summary.duration_ms).ok()
        } else if let Some(ref probe_bin) = ffmpeg_status.ffprobe_path {
            media::probe_duration_ms(probe_bin, &detail.summary.media_path)
                .await
                .ok()
        } else {
            None
        };

        let _ = channel.send(MultiPassEvent::Stage {
            project_id: project_id.clone(),
            pass_number: 2,
            total_passes,
            stage: "extracting_audio".to_string(),
            label: format!("извлечение аудио 16 кГц для {total_passes} прогонов"),
            device_label: "FFmpeg".to_string(),
            notice: None,
        });

        let extracted = match media::extract_audio_pcm_16k(
            &ffmpeg_bin,
            &detail.summary.media_path,
            estimated_duration_ms,
            &async_cancel,
            |extracted_ms, total_ms| {
                #[allow(clippy::cast_precision_loss)]
                let pct = total_ms.map_or(20.0_f32, |tot| {
                    if tot == 0 {
                        20.0
                    } else {
                        ((extracted_ms as f32 / tot as f32) * 100.0).clamp(0.0, 99.0)
                    }
                });
                let _ = channel.send(MultiPassEvent::Progress {
                    project_id: project_id.clone(),
                    pass_number: 2,
                    total_passes,
                    percent: pct,
                    speed_xrt: None,
                    label: "извлечение аудиопотока 16 кГц".to_string(),
                    device_label: "FFmpeg".to_string(),
                });
            },
        )
        .await
        {
            Ok(samples) => samples,
            Err(MeetupError::Cancelled) => {
                let _ = channel.send(MultiPassEvent::Cancelled { project_id });
                return Err(CommandError::from(MeetupError::Cancelled));
            }
            Err(err) => {
                let _ = channel.send(MultiPassEvent::Failed {
                    project_id,
                    message: err.to_string(),
                });
                return Err(CommandError::from(err));
            }
        };
        Some(extracted)
    };

    // Reconstruct speaker intervals from Pass 1 segments so speaker IDs remain consistent
    // across all additional passes even after application restarts.
    let fallback_speaker_intervals: Vec<SpeakerInterval> = detail
        .segments
        .iter()
        .map(|s| SpeakerInterval {
            speaker_id: s.speaker_id,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            confidence: 1.0,
        })
        .collect();

    let job = MultiPassJob {
        project_id,
        pcm,
        fallback_speaker_intervals,
        extra_passes,
        asr_model_path,
        vad_model_path,
        speaker_count_hint: settings.speaker_count_hint,
        device_preference: settings.device_preference,
        cpu_threads: settings.cpu_threads,
        unload_vram_after_run: settings.unload_vram_after_run,
        language: settings.language,
        base_vad_threshold: settings.vad_threshold,
        vocab_entries,
        base_vocab_boost: settings.vocab_boost_strength,
        cancel_token: native_cancel,
        storage: state.storage.clone(),
        channel,
    };

    state
        .engine
        .submit_multipass(job)
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn get_multipass_bundle(
    state: State<'_, AppState>,
    project_id: String,
) -> CmdResult<MultipassBundleInfo> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || -> AppResult<MultipassBundleInfo> {
        let detail = storage
            .get_project(&project_id)?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".to_string()))?;
        let profiles = storage.list_vocab_profiles()?;
        let vocab = vocabulary::collect_active_entries(&profiles);
        let content = render_multipass_bundle(&detail, &detail.passes, &vocab);
        let saved_path =
            write_multipass_bundle(&storage.bundles_dir(), &detail, &detail.passes, &vocab)?;
        Ok(MultipassBundleInfo {
            bundle_path: saved_path.to_string_lossy().into_owned(),
            content,
        })
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn export_multipass_bundle(
    state: State<'_, AppState>,
    project_id: String,
    dest_path: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    let content = tokio::task::spawn_blocking(move || -> AppResult<String> {
        let detail = storage
            .get_project(&project_id)?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".to_string()))?;
        let profiles = storage.list_vocab_profiles()?;
        let vocab = vocabulary::collect_active_entries(&profiles);
        let _ = write_multipass_bundle(&storage.bundles_dir(), &detail, &detail.passes, &vocab)?;
        Ok(render_multipass_bundle(&detail, &detail.passes, &vocab))
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)?;

    tokio::fs::write(&dest_path, content)
        .await
        .map_err(MeetupError::from)
        .map_err(CommandError::from)
}

#[tauri::command]
pub async fn summarize_project(
    state: State<'_, AppState>,
    project_id: String,
    include_extra_passes: bool,
    include_vocabulary: Option<bool>,
    custom_instructions: Option<String>,
    channel: Channel<SummaryEvent>,
) -> CmdResult<ProjectSummaryRecord> {
    let storage = state.storage.clone();
    let pid = project_id.clone();
    let use_vocab = include_vocabulary.unwrap_or(true);

    let (ai_settings, detail, vocab) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let ai_settings = storage.load_ai_settings()?;
        let detail = storage
            .get_project(&pid)?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".to_string()))?;
        let vocab = if use_vocab {
            let profiles = storage.list_vocab_profiles()?;
            vocabulary::collect_active_entries(&profiles)
        } else {
            Vec::new()
        };
        Ok((ai_settings, detail, vocab))
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)?;

    let _ = state.cancel_active_summary();
    let cancel = CancellationToken::new();
    state.set_active_summary(Some(cancel.clone()));

    let res = ai::summarize_project_streaming(
        &state.http_client,
        &state.storage,
        &ai_settings,
        &detail,
        &detail.passes,
        &vocab,
        include_extra_passes,
        custom_instructions.as_deref(),
        &cancel,
        |ev| {
            let _ = channel.send(ev);
        },
    )
    .await;

    state.set_active_summary(None);

    match res {
        Ok(record) => Ok(record),
        Err(MeetupError::Cancelled) => Err(CommandError::from(MeetupError::Cancelled)),
        Err(err) => {
            let _ = channel.send(SummaryEvent::Failed {
                project_id,
                message: err.to_string(),
            });
            Err(CommandError::from(err))
        }
    }
}

#[must_use]
#[tauri::command]
pub fn cancel_summarization(state: State<'_, AppState>) -> bool {
    state.cancel_active_summary()
}

#[tauri::command]
pub async fn edit_project_summary(
    state: State<'_, AppState>,
    project_id: String,
    expected: String,
    replacement: String,
) -> CmdResult<ProjectSummaryRecord> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        storage.edit_project_summary(&project_id, &expected, &replacement)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}

#[tauri::command]
pub async fn export_summary(
    state: State<'_, AppState>,
    project_id: String,
    format: SummaryExportFormat,
    dest_path: String,
) -> CmdResult<()> {
    let storage = state.storage.clone();
    let rendered = tokio::task::spawn_blocking(move || -> AppResult<String> {
        let detail = storage
            .get_project(&project_id)?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".to_string()))?;
        let summary = detail.ai_summary.ok_or_else(|| {
            MeetupError::InvalidInput("в проекте ещё нет сгенерированного AI-резюме".to_string())
        })?;
        Ok(export_summary_text(
            &detail.summary.title,
            &summary.content_md,
            format,
        ))
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)?;

    tokio::fs::write(&dest_path, rendered)
        .await
        .map_err(MeetupError::from)
        .map_err(CommandError::from)
}

async fn create_new_project(
    storage: &Storage,
    media_path: &str,
    estimated_duration_ms: Option<u64>,
    requested_title: Option<&str>,
) -> CmdResult<ProjectSummary> {
    let file_title = Path::new(media_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Новый митап");
    let title = requested_title
        .map(str::trim)
        .filter(|title| {
            !title.is_empty()
                && title.chars().nth(160).is_none()
                && !title.chars().any(char::is_control)
        })
        .unwrap_or(file_title)
        .to_string();
    let dur_i64 = i64::try_from(estimated_duration_ms.unwrap_or(0)).unwrap_or(0);
    let media_owned = media_path.to_string();
    let store = storage.clone();

    tokio::task::spawn_blocking(move || {
        store.create_project(&title, &media_owned, dur_i64, None, None, None)
    })
    .await
    .map_err(|e| CommandError::new("runtime", e.to_string()))?
    .map_err(CommandError::from)
}
