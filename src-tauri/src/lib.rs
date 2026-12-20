pub mod ai;
pub mod commands;
mod cuda;
mod cuda_policy;
pub mod diarization;
pub mod engine;
pub mod error;
pub mod export;
pub mod hardware;
mod http;
pub mod media;
pub mod models;
pub mod storage;
pub mod vocabulary;

use anyhow::Context;
use tauri::Manager;

use crate::commands::AppState;
use crate::engine::EngineHandle;
use crate::storage::Storage;

/// Configure native OS window vibrancy (Acrylic / Mica on Windows 10/11, Vibrancy on macOS)
/// with graceful fallback when DWM composition is unavailable.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn apply_window_vibrancy(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        // Prefer Acrylic for the calm frosted-glass translucency; safely fall back to Mica.
        if let Err(acrylic_err) = window_vibrancy::apply_acrylic(window, Some((11, 14, 20, 170))) {
            tracing::debug!("Acrylic unavailable ({acrylic_err}), trying Mica");
            if let Err(mica_err) = window_vibrancy::apply_mica(window, Some(true)) {
                tracing::debug!("Mica unavailable ({mica_err}), using CSS glass fallback");
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Err(err) = window_vibrancy::apply_vibrancy(
            window,
            window_vibrancy::NSVisualEffectMaterial::HudWindow,
            None,
            Some(16.0),
        ) {
            tracing::debug!("macOS vibrancy unavailable ({err}), using CSS glass fallback");
        }
    }
}

/// Dispatch an explicit native diagnostic without reading or writing user data.
#[must_use]
pub fn native_diagnostic(arg: &std::ffi::OsStr) -> Option<std::process::ExitCode> {
    cuda::probe_argument(arg)
}

/// Entry point for the `meetup.` Tauri v2 desktop application.
///
/// Logs startup and event-loop failures without panicking.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(err) = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("meetup=info,warn")),
        )
        .try_init()
    {
        eprintln!("meetup: could not initialize tracing: {err}");
    }

    // Silence verbose C-level ggml logs in production UI runs.
    transcribe_cpp::disable_logging();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .context("не удалось определить папку данных приложения")?;
            let db_path = app_data_dir.join("meetup.db");
            let models_dir = app_data_dir.join("models");

            let storage = Storage::open(&db_path, &models_dir)
                .context("не удалось инициализировать локальную базу данных")?;
            // Complete native registration before discovery, model loads, or worker startup.
            let cuda = cuda::Control::start(&app_data_dir)?;
            app.manage(cuda);
            let engine = EngineHandle::spawn()
                .context("не удалось запустить фоновый движок распознавания")?;

            let state = AppState::try_new(storage, engine)
                .context("не удалось инициализировать состояние приложения")?;
            app.manage(state);

            #[cfg(any(target_os = "windows", target_os = "macos"))]
            if let Some(window) = app.get_webview_window("main") {
                apply_window_vibrancy(&window);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cuda::get_cuda_status,
            cuda::set_cuda_enabled,
            commands::get_bootstrap_state,
            commands::refresh_hardware,
            commands::check_ffmpeg,
            commands::scan_models,
            commands::save_settings,
            commands::unload_models,
            commands::download_model,
            commands::cancel_download,
            commands::list_projects,
            commands::get_project,
            commands::rename_project,
            commands::check_project_recording,
            commands::relink_project_media,
            commands::delete_project,
            commands::get_playback_position,
            commands::save_playback_position,
            commands::list_project_pins,
            commands::set_project_pin,
            commands::list_project_bookmarks,
            commands::set_project_bookmark,
            commands::label_project_bookmark,
            commands::rename_speaker,
            commands::reassign_segment_speaker,
            commands::correct_timed_word,
            commands::search_transcripts,
            commands::list_vocab_profiles,
            commands::upsert_vocab_profile,
            commands::delete_vocab_profile,
            commands::import_vocab_file,
            commands::export_vocab_file,
            commands::export_transcript,
            commands::start_transcription,
            commands::cancel_transcription,
            commands::get_ai_settings,
            commands::save_ai_settings,
            commands::fetch_ai_models,
            commands::test_ai_connection,
            commands::run_additional_passes,
            commands::get_multipass_bundle,
            commands::export_multipass_bundle,
            commands::summarize_project,
            commands::cancel_summarization,
            commands::edit_project_summary,
            commands::export_summary,
        ]);

    match builder.build(tauri::generate_context!()) {
        Ok(app) => app.run(|handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(cuda) = handle.try_state::<cuda::Control>() {
                    cuda.clean_exit(|| {
                        handle
                            .try_state::<AppState>()
                            .is_some_and(|s| s.stop_native_session())
                    });
                }
            }
        }),
        Err(err) => tracing::error!("fatal Tauri runtime error: {err}"),
    }
}
