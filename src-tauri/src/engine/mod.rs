mod multipass;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use serde::Serialize;
use tauri::ipc::Channel;
use transcribe_cpp::{
    Backend, CancelToken as NativeCancelToken, DiarizeOptions, DiarizeSessionOptions, Feature,
    Model, ModelOptions, Role, RunExtension, RunOptions, SessionOptions, TimestampKind,
    TranscriptStyle, VadOptions, VadSessionOptions, WhisperRunOptions,
};

use crate::commands::deliver;
use crate::diarization::{DialogueSegment, SpeakerInterval, SpeakerTimeline, TimedWord};
use crate::error::{AppResult, MeetupError};
use crate::hardware::{self, DevicePreference, ResolvedCompute};
use crate::media::TARGET_SAMPLE_RATE;
use crate::models::PassModel;
use crate::storage::{DecodeMode, Storage, TranscriptPass};
use crate::vocabulary::postprocess::VocabPostProcessor;
use crate::vocabulary::trie::BpePrefixTrie;
use crate::vocabulary::VocabEntry;

/// Fallback window size (25 seconds) when Silero VAD GGUF is not yet installed.
const FALLBACK_CHUNK_SEC: usize = 25;
/// Small minimum chunk length (1 second) to avoid degenerate slices.
const FALLBACK_MIN_CHUNK_SAMPLES: usize = TARGET_SAMPLE_RATE as usize;
/// Max VAD speech window duration fed to Orukeet/Parakeet TDT (28 seconds).
const VAD_MAX_SPEECH_MS: i32 = 28_000;
/// Maximum allowed additional passes (`1..=5`).
pub const MAX_EXTRA_PASSES: u8 = 5;

/// Real-time pipeline events streamed from Rust to Svelte 5 via `tauri::ipc::Channel`.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TranscribeEvent {
    Stage {
        stage: String,
        device_label: String,
        notice: Option<String>,
    },
    Progress {
        stage: String,
        percent: f32,
        speed_xrt: Option<f32>,
        device_label: String,
    },
    SegmentBatch {
        project_id: String,
        segments: Vec<DialogueSegment>,
    },
    Completed {
        project_id: String,
        total_segments: usize,
        duration_ms: i64,
        speed_xrt: f32,
        device_label: String,
    },
    Cancelled {
        project_id: String,
    },
    Failed {
        project_id: String,
        message: String,
    },
}

/// Real-time events streamed during `run_additional_passes`.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MultiPassEvent {
    Stage {
        project_id: String,
        pass_number: u8,
        total_passes: u8,
        stage: String,
        label: String,
        device_label: String,
        notice: Option<String>,
    },
    Progress {
        project_id: String,
        pass_number: u8,
        total_passes: u8,
        percent: f32,
        speed_xrt: Option<f32>,
        label: String,
        device_label: String,
    },
    PassCompleted {
        project_id: String,
        pass: TranscriptPass,
    },
    Completed {
        project_id: String,
        total_passes: u8,
        bundle_path: Option<String>,
        warning: Option<String>,
    },
    Cancelled {
        project_id: String,
    },
    Failed {
        project_id: String,
        message: String,
    },
}

/// Deterministic configuration for one additional STT pass (`прогон 2` .. `прогон 6`).
#[derive(Debug, Clone)]
pub struct PassProfile {
    pub pass_number: u8,
    pub label: String,
    pub params_summary: String,
    pub decode_mode: DecodeMode,
    pub vad_threshold: f32,
    pub vad_min_speech_ms: i32,
    pub vad_min_silence_ms: i32,
    pub vad_speech_pad_ms: i32,
    pub vad_max_speech_ms: i32,
    pub fallback_chunk_sec: usize,
    pub fallback_shift_sec: usize,
    pub vocab_boost_strength: f32,
    pub whisper_temperature: f32,
    pub whisper_temperature_inc: f32,
    pub whisper_no_speech_thold: f32,
    pub whisper_logprob_thold: f32,
    pub prefer_verbatim: bool,
}

/// Build `1..=5` deterministic complementary pass profiles relative to primary Pass 1 settings.
#[must_use]
pub fn build_pass_profiles(
    extra_passes: u8,
    base_vad_threshold: f32,
    base_vocab_boost: f32,
) -> Vec<PassProfile> {
    let count = extra_passes.clamp(1, MAX_EXTRA_PASSES);
    let mut profiles = Vec::with_capacity(usize::from(count));

    for idx in 1..=count {
        profiles.push(build_single_pass_profile(
            idx,
            base_vad_threshold,
            base_vocab_boost,
        ));
    }

    profiles
}

fn build_single_pass_profile(
    idx: u8,
    base_vad_threshold: f32,
    base_vocab_boost: f32,
) -> PassProfile {
    let pass_number = idx + 1;
    match idx {
        1 => vocabulary_pass(pass_number, base_vad_threshold, base_vocab_boost),
        2 => quiet_speech_pass(pass_number, base_vad_threshold, base_vocab_boost),
        3 => short_window_pass(pass_number, base_vad_threshold, base_vocab_boost),
        4 => long_window_pass(pass_number, base_vad_threshold, base_vocab_boost),
        _ => shifted_pass(pass_number, base_vad_threshold, base_vocab_boost),
    }
}

fn vocabulary_pass(pass_number: u8, base_vad_threshold: f32, base_vocab_boost: f32) -> PassProfile {
    let vad = (base_vad_threshold - 0.04).clamp(0.15, 0.90);
    let vocab = (base_vocab_boost + 0.25).clamp(0.75, 1.0);
    PassProfile {
        pass_number,
        label: "beam + усиленный словарь".to_string(),
        params_summary: format!("BeamSearch, VAD={vad:.2}, словарь={vocab:.2}"),
        decode_mode: DecodeMode::BeamSearch,
        vad_threshold: vad,
        vad_min_speech_ms: 220,
        vad_min_silence_ms: 320,
        vad_speech_pad_ms: 160,
        vad_max_speech_ms: 26_000,
        fallback_chunk_sec: 22,
        fallback_shift_sec: 4,
        vocab_boost_strength: vocab,
        whisper_temperature: 0.0,
        whisper_temperature_inc: 0.2,
        whisper_no_speech_thold: 0.55,
        whisper_logprob_thold: -1.0,
        prefer_verbatim: false,
    }
}

fn quiet_speech_pass(
    pass_number: u8,
    base_vad_threshold: f32,
    base_vocab_boost: f32,
) -> PassProfile {
    let vad = (base_vad_threshold - 0.14).clamp(0.15, 0.85);
    let vocab = (base_vocab_boost + 0.15).clamp(0.55, 0.95);
    PassProfile {
        pass_number,
        label: "тихие реплики (ниже VAD) + широкий контекст".to_string(),
        params_summary: format!("BeamSearch, VAD={vad:.2}, pad=240ms, t=0.2"),
        decode_mode: DecodeMode::BeamSearch,
        vad_threshold: vad,
        vad_min_speech_ms: 160,
        vad_min_silence_ms: 220,
        vad_speech_pad_ms: 240,
        vad_max_speech_ms: 22_000,
        fallback_chunk_sec: 18,
        fallback_shift_sec: 7,
        vocab_boost_strength: vocab,
        whisper_temperature: 0.2,
        whisper_temperature_inc: 0.2,
        whisper_no_speech_thold: 0.45,
        whisper_logprob_thold: -1.2,
        prefer_verbatim: true,
    }
}

fn short_window_pass(
    pass_number: u8,
    base_vad_threshold: f32,
    base_vocab_boost: f32,
) -> PassProfile {
    let vad = (base_vad_threshold - 0.08).clamp(0.15, 0.90);
    let vocab = (base_vocab_boost + 0.10).clamp(0.50, 0.92);
    PassProfile {
        pass_number,
        label: "короткие окна VAD + вариативность".to_string(),
        params_summary: format!("BeamSearch, VAD={vad:.2}, max=15s, t=0.35"),
        decode_mode: DecodeMode::BeamSearch,
        vad_threshold: vad,
        vad_min_speech_ms: 180,
        vad_min_silence_ms: 180,
        vad_speech_pad_ms: 200,
        vad_max_speech_ms: 15_000,
        fallback_chunk_sec: 15,
        fallback_shift_sec: 10,
        vocab_boost_strength: vocab,
        whisper_temperature: 0.35,
        whisper_temperature_inc: 0.2,
        whisper_no_speech_thold: 0.50,
        whisper_logprob_thold: -1.1,
        prefer_verbatim: true,
    }
}

fn long_window_pass(
    pass_number: u8,
    base_vad_threshold: f32,
    base_vocab_boost: f32,
) -> PassProfile {
    let vad = (base_vad_threshold + 0.06).clamp(0.20, 0.92);
    let vocab = (base_vocab_boost + 0.20).clamp(0.60, 0.98);
    PassProfile {
        pass_number,
        label: "длинные окна + строгий VAD".to_string(),
        params_summary: format!("BeamSearch, VAD={vad:.2}, max=29s, словарь={vocab:.2}"),
        decode_mode: DecodeMode::BeamSearch,
        vad_threshold: vad,
        vad_min_speech_ms: 280,
        vad_min_silence_ms: 420,
        vad_speech_pad_ms: 140,
        vad_max_speech_ms: 29_000,
        fallback_chunk_sec: 28,
        fallback_shift_sec: 12,
        vocab_boost_strength: vocab,
        whisper_temperature: 0.15,
        whisper_temperature_inc: 0.25,
        whisper_no_speech_thold: 0.65,
        whisper_logprob_thold: -0.85,
        prefer_verbatim: false,
    }
}

fn shifted_pass(pass_number: u8, base_vad_threshold: f32, base_vocab_boost: f32) -> PassProfile {
    let vad = (base_vad_threshold - 0.10).clamp(0.15, 0.90);
    let vocab = (base_vocab_boost * 0.85).clamp(0.35, 0.85);
    PassProfile {
        pass_number,
        label: "сдвинутое разбиение + мягкий словарь".to_string(),
        params_summary: format!("Greedy, VAD={vad:.2}, pad=300ms, t=0.45"),
        decode_mode: DecodeMode::Greedy,
        vad_threshold: vad,
        vad_min_speech_ms: 200,
        vad_min_silence_ms: 260,
        vad_speech_pad_ms: 300,
        vad_max_speech_ms: 20_000,
        fallback_chunk_sec: 20,
        fallback_shift_sec: 5,
        vocab_boost_strength: vocab,
        whisper_temperature: 0.45,
        whisper_temperature_inc: 0.2,
        whisper_no_speech_thold: 0.40,
        whisper_logprob_thold: -1.3,
        prefer_verbatim: false,
    }
}

/// Complete job payload handed from the async command to the dedicated OS worker thread.
pub struct TranscribeJob {
    pub project_id: String,
    pub media_path: String,
    pub pcm: Vec<f32>,
    pub asr_model_path: PathBuf,
    pub vad_model_path: Option<PathBuf>,
    pub diarize_model_path: Option<PathBuf>,
    pub diarization_enabled: bool,
    pub speaker_count_hint: Option<u32>,
    pub device_preference: DevicePreference,
    pub cpu_threads: u32,
    pub unload_vram_after_run: bool,
    pub language: String,
    pub vad_threshold: f32,
    pub decode_mode: DecodeMode,
    pub vocab_entries: Vec<VocabEntry>,
    pub vocab_boost_strength: f32,
    pub cancel_token: NativeCancelToken,
    pub storage: Storage,
    pub channel: Channel<TranscribeEvent>,
}

/// Job payload for running 1..=5 additional complementary STT passes on a project.
pub struct MultiPassJob {
    pub project_id: String,
    pub media_path: String,
    /// `None` reuses the worker's cached 16 kHz PCM stream; `Some` supplies freshly extracted PCM.
    pub pcm: Option<Vec<f32>>,
    pub fallback_speaker_intervals: Vec<SpeakerInterval>,
    pub total_passes: u8,
    pub plan: Vec<(PassProfile, PassModel)>,
    pub vad_model_path: Option<PathBuf>,
    pub speaker_count_hint: Option<u32>,
    pub device_preference: DevicePreference,
    pub cpu_threads: u32,
    pub unload_vram_after_run: bool,
    pub language: String,
    pub vocab_entries: Vec<VocabEntry>,
    pub cancel_token: NativeCancelToken,
    pub storage: Storage,
    pub channel: Channel<MultiPassEvent>,
}

enum WorkerMessage {
    Transcribe(Box<TranscribeJob>),
    MultiPass(Box<MultiPassJob>),
    HasCachedAudio {
        project_id: String,
        media_path: String,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    UnloadModels,
    Shutdown(mpsc::SyncSender<()>),
}

/// Lightweight handle to the dedicated GGML inference worker thread.
/// Owns only an `mpsc::Sender` (no `Arc<Mutex<Model>>`!).
pub struct EngineHandle {
    tx: Sender<WorkerMessage>,
}

impl EngineHandle {
    /// Spawn the dedicated background OS thread for GGML inference.
    ///
    /// # Errors
    /// Returns [`MeetupError::Engine`] if the OS thread cannot be spawned.
    pub fn spawn() -> AppResult<Self> {
        let (tx, rx) = mpsc::channel::<WorkerMessage>();

        thread::Builder::new()
            .name("meetup-ggml-worker".to_string())
            .spawn(move || {
                let mut worker = InferenceWorker::default();
                while let Ok(msg) = rx.recv() {
                    match msg {
                        WorkerMessage::Transcribe(job) => worker.run_job(*job),
                        WorkerMessage::MultiPass(job) => worker.run_multipass_job(*job),
                        WorkerMessage::HasCachedAudio {
                            project_id,
                            media_path,
                            reply,
                        } => {
                            let hit = worker.cached_audio.as_ref().is_some_and(|c| {
                                c.matches(&project_id, &media_path) && !c.pcm.is_empty()
                            });
                            if reply.send(hit).is_err() {
                                tracing::debug!("audio cache query receiver disconnected");
                            }
                        }
                        WorkerMessage::UnloadModels => worker.unload_all(),
                        WorkerMessage::Shutdown(done) => {
                            // Drop models and their native contexts on their owning OS thread.
                            drop(rx); // Reject any late asynchronous submission before acknowledging.
                            drop(worker);
                            if done.send(()).is_err() {
                                tracing::debug!("shutdown acknowledgement receiver closed");
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|e| {
                MeetupError::Engine(format!("не удалось запустить поток инференса: {e}"))
            })?;

        Ok(Self { tx })
    }

    /// Acknowledge only after queued native work and all model destructors completed.
    /// A stalled driver or a disconnected worker must not certify a clean CUDA session.
    pub(crate) fn shutdown_confirmed(&self, budget: std::time::Duration) -> bool {
        let (done, receiver) = mpsc::sync_channel(1);
        self.tx.send(WorkerMessage::Shutdown(done)).is_ok() && receiver.recv_timeout(budget).is_ok()
    }

    /// Enqueue a transcription job on the dedicated inference thread.
    ///
    /// # Errors
    /// Returns [`MeetupError::Engine`] if the worker thread has terminated.
    pub fn submit(&self, job: TranscribeJob) -> AppResult<()> {
        self.tx
            .send(WorkerMessage::Transcribe(Box::new(job)))
            .map_err(|_| MeetupError::Engine("поток распознавания недоступен".to_string()))
    }

    /// Enqueue a multi-pass consensus transcription job on the dedicated inference thread.
    ///
    /// # Errors
    /// Returns [`MeetupError::Engine`] if the worker thread has terminated.
    pub fn submit_multipass(&self, job: MultiPassJob) -> AppResult<()> {
        self.tx
            .send(WorkerMessage::MultiPass(Box::new(job)))
            .map_err(|_| MeetupError::Engine("поток распознавания недоступен".to_string()))
    }

    /// Check without shared mutexes whether the worker currently caches 16 kHz PCM for `project_id`.
    ///
    /// # Errors
    /// Returns an error if the inference worker is no longer available.
    pub async fn has_cached_audio(&self, project_id: &str, media_path: &str) -> AppResult<bool> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.tx
            .send(WorkerMessage::HasCachedAudio {
                project_id: project_id.to_string(),
                media_path: media_path.to_string(),
                reply,
            })
            .map_err(|_| MeetupError::Engine("поток распознавания недоступен".into()))?;
        result.await.map_err(|_| {
            MeetupError::Engine("поток распознавания завершился до проверки кэша".into())
        })
    }

    /// Explicitly release cached GPU/CPU model weights to free VRAM immediately.
    ///
    /// # Errors
    /// Returns an error when the inference worker has stopped.
    pub fn unload_models(&self) -> AppResult<()> {
        self.tx
            .send(WorkerMessage::UnloadModels)
            .map_err(|_| MeetupError::Engine("поток распознавания недоступен".into()))
    }
}

struct CachedModel {
    path: PathBuf,
    backend_kind: String,
    registry_index: Option<usize>,
    model: Model,
}

struct CachedAudio {
    project_id: String,
    media_path: String,
    pcm: Vec<f32>,
    speaker_intervals: Vec<SpeakerInterval>,
}

impl CachedAudio {
    fn matches(&self, project_id: &str, media_path: &str) -> bool {
        self.project_id == project_id && self.media_path == media_path
    }
}

/// State owned exclusively by the dedicated OS inference thread.
#[derive(Default)]
struct InferenceWorker {
    asr: Option<CachedModel>,
    asr_route: Option<(DevicePreference, u32, ResolvedCompute)>,
    vad: Option<CachedModel>,
    diarize: Option<CachedModel>,
    cached_audio: Option<CachedAudio>,
}

impl InferenceWorker {
    fn unload_accelerated(&mut self) {
        if self
            .asr_route
            .as_ref()
            .is_some_and(|(_, _, r)| r.backend != Backend::Cpu)
        {
            self.unload_all();
        }
    }

    fn unload_all(&mut self) {
        self.asr_route = None;
        self.asr = None;
        self.vad = None;
        self.diarize = None;
    }

    fn run_job(&mut self, mut job: TranscribeJob) {
        let start = Instant::now();
        let event = match self.transcribe(&mut job, start) {
            Ok(event) => event,
            Err(MeetupError::Cancelled) => TranscribeEvent::Cancelled {
                project_id: job.project_id,
            },
            Err(err) => TranscribeEvent::Failed {
                project_id: job.project_id,
                message: err.to_string(),
            },
        };
        if job.unload_vram_after_run {
            self.unload_accelerated();
        }
        deliver(&job.channel, event);
    }

    fn transcribe(
        &mut self,
        job: &mut TranscribeJob,
        start: Instant,
    ) -> AppResult<TranscribeEvent> {
        let duration = sample_duration(job.pcm.len());
        let duration_ms = i64::try_from(duration.as_millis())
            .map_err(|_| MeetupError::Media("слишком длинная запись".into()))?;
        let (asr, device) = self.load_asr_with_fallback(
            &job.asr_model_path,
            &job.device_preference,
            job.cpu_threads,
            false,
            |device_label, notice| {
                deliver(
                    &job.channel,
                    TranscribeEvent::Stage {
                        stage: "loading_model".into(),
                        device_label: device_label.into(),
                        notice,
                    },
                );
            },
        )?;
        let device_label = format_active_device_label(&asr, &device);
        job.storage.update_project_meta(
            &job.project_id,
            Some(duration_ms),
            (job.language != "auto").then_some(job.language.as_str()),
            job.asr_model_path.file_name().and_then(|n| n.to_str()),
            Some(&device_label),
        )?;
        if job.cancel_token.is_cancelled() {
            return Err(MeetupError::Cancelled);
        }
        let windows = self.primary_windows(job)?;
        let speaker_intervals = if job.diarization_enabled {
            match self.run_diarization(job, &device, &device_label) {
                Ok(intervals) => intervals,
                Err(MeetupError::Cancelled) => return Err(MeetupError::Cancelled),
                Err(err) => {
                    tracing::warn!("Diarization skipped: {err}");
                    deliver(
                        &job.channel,
                        TranscribeEvent::Stage {
                            stage: "transcribing".into(),
                            device_label: device_label.clone(),
                            notice: Some(format!("разделение спикеров пропущено: {err}")),
                        },
                    );
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        let segments =
            Self::primary_segments(job, &asr, &windows, &speaker_intervals, &device_label)?;
        job.storage
            .save_project_segments(&job.project_id, &segments)?;
        self.cached_audio = Some(CachedAudio {
            project_id: job.project_id.clone(),
            media_path: std::mem::take(&mut job.media_path),
            pcm: std::mem::take(&mut job.pcm),
            speaker_intervals,
        });
        Ok(TranscribeEvent::Completed {
            project_id: std::mem::take(&mut job.project_id),
            total_segments: segments.len(),
            duration_ms,
            speed_xrt: duration.as_secs_f32() / start.elapsed().as_secs_f32().max(0.05),
            device_label,
        })
    }

    fn primary_windows(&mut self, job: &TranscribeJob) -> AppResult<Vec<(usize, usize)>> {
        let vad_cfg = VadWindowConfig {
            threshold: job.vad_threshold,
            min_speech_ms: 250,
            min_silence_ms: 300,
            speech_pad_ms: 120,
            max_speech_ms: VAD_MAX_SPEECH_MS,
            fallback_chunk_sec: FALLBACK_CHUNK_SEC,
            fallback_shift_sec: 0,
        };
        Ok(
            match self.compute_speech_windows_with(
                &job.pcm,
                job.vad_model_path.as_deref(),
                job.cpu_threads,
                &job.cancel_token,
                &vad_cfg,
            ) {
                Ok(w) => w,
                Err(MeetupError::Cancelled) => return Err(MeetupError::Cancelled),
                Err(err) => {
                    tracing::warn!("VAD failed, falling back to fixed windows: {err}");
                    build_fallback_windows(
                        &job.pcm,
                        vad_cfg.fallback_chunk_sec,
                        vad_cfg.fallback_shift_sec,
                    )
                }
            },
        )
    }

    fn primary_segments(
        job: &TranscribeJob,
        asr_model: &Model,
        windows: &[(usize, usize)],
        speaker_intervals: &[SpeakerInterval],
        active_device_label: &str,
    ) -> AppResult<Vec<DialogueSegment>> {
        // 4. Two-stage meetup vocabulary pipeline + pass execution.
        deliver(
            &job.channel,
            TranscribeEvent::Stage {
                stage: "transcribing".to_string(),
                device_label: active_device_label.to_owned(),
                notice: None,
            },
        );

        let asr_params = AsrPassParams {
            window_failure: WindowFailure::KeepPrimarySegments,
            language: &job.language,
            decode_mode: job.decode_mode,
            cpu_threads: job.cpu_threads,
            speaker_count_hint: job.speaker_count_hint,
            vocab_entries: &job.vocab_entries,
            vocab_boost_strength: job.vocab_boost_strength,
            whisper_ext: None,
            prefer_verbatim: false,
        };

        run_asr_pass_on_windows(
            asr_model,
            &job.pcm,
            windows,
            speaker_intervals,
            &asr_params,
            &job.cancel_token,
            AsrCallbacks {
                on_batch: &mut |batch| {
                    deliver(
                        &job.channel,
                        TranscribeEvent::SegmentBatch {
                            project_id: job.project_id.clone(),
                            segments: batch.to_vec(),
                        },
                    );
                },
                on_progress: &mut |pct, xrt| {
                    deliver(
                        &job.channel,
                        TranscribeEvent::Progress {
                            stage: "transcribing".to_string(),
                            percent: pct,
                            speed_xrt: Some(xrt),
                            device_label: active_device_label.to_owned(),
                        },
                    );
                },
            },
        )
    }

    fn load_asr_with_fallback<F>(
        &mut self,
        asr_model_path: &Path,
        device_preference: &DevicePreference,
        cpu_threads: u32,
        reuse_fallback: bool,
        mut on_stage: F,
    ) -> AppResult<(Model, ResolvedCompute)>
    where
        F: FnMut(&str, Option<String>),
    {
        if let (Some(model), Some((preference, threads, route))) = (&self.asr, &self.asr_route) {
            let can_reuse = route.backend != Backend::Cpu
                || *device_preference == DevicePreference::Cpu
                || reuse_fallback;
            if can_reuse
                && model.path == asr_model_path
                && preference == device_preference
                && *threads == cpu_threads
            {
                on_stage(&route.device_label, route.fallback_notice.clone());
                // Both owned handles refer to the same native weights; inference also needs mutable access to the worker for VAD.
                return Ok((model.model.clone(), route.clone()));
            }
        }
        // Query free VRAM only after dropping the previous ASR allocation.
        self.asr = None;
        self.asr_route = None;
        let model_bytes = std::fs::metadata(asr_model_path).map_or(0, |m| m.len());
        let hw = hardware::discover_hardware();
        let mut resolved = hardware::select_compute_device(device_preference, model_bytes, &hw);

        on_stage(&resolved.device_label, resolved.fallback_notice.clone());

        let model = match self.ensure_model(ModelSlot::Asr, asr_model_path, &resolved) {
            Ok(model) => model,
            Err(gpu_err) if resolved.backend != Backend::Cpu => {
                tracing::warn!("GPU model load failed, falling back to CPU: {gpu_err}");
                let fallback_notice =
                    Some("видеокарта не смогла загрузить модель — переключено на CPU".to_string());
                resolved = ResolvedCompute {
                    backend: Backend::Cpu,
                    device_label: format!("CPU ({cpu_threads} потоков)"),
                    backend_kind: "cpu".to_string(),
                    registry_index: None,
                    fallback_notice: fallback_notice.clone(),
                };
                on_stage(&resolved.device_label, fallback_notice);
                self.ensure_model(ModelSlot::Asr, asr_model_path, &resolved)?
            }
            Err(err) => return Err(err),
        };
        self.asr_route = Some((device_preference.clone(), cpu_threads, resolved.clone()));
        Ok((model, resolved))
    }

    fn compute_speech_windows_with(
        &mut self,
        pcm: &[f32],
        vad_model_path: Option<&Path>,
        cpu_threads: u32,
        cancel_token: &NativeCancelToken,
        cfg: &VadWindowConfig,
    ) -> AppResult<Vec<(usize, usize)>> {
        let Some(vad_path) = vad_model_path else {
            return Ok(build_fallback_windows(
                pcm,
                cfg.fallback_chunk_sec,
                cfg.fallback_shift_sec,
            ));
        };
        if !vad_path.is_file() {
            return Ok(build_fallback_windows(
                pcm,
                cfg.fallback_chunk_sec,
                cfg.fallback_shift_sec,
            ));
        }

        // Silero VAD is tiny (1.2 MB) and runs ultra-fast on CPU without consuming GPU VRAM.
        let vad_compute = ResolvedCompute {
            backend: Backend::Cpu,
            device_label: "CPU".to_string(),
            backend_kind: "cpu".to_string(),
            registry_index: None,
            fallback_notice: None,
        };
        let vad_model = self.ensure_model(ModelSlot::Vad, vad_path, &vad_compute)?;
        if !vad_model.roles().contains(Role::Vad) {
            return Ok(build_fallback_windows(
                pcm,
                cfg.fallback_chunk_sec,
                cfg.fallback_shift_sec,
            ));
        }

        let n_threads = i32::try_from(cpu_threads.clamp(1, 8)).unwrap_or(2);
        let mut vad_session = vad_model
            .vad_session_with(&VadSessionOptions { n_threads })
            .map_err(|e| MeetupError::Engine(format!("VAD сессия: {e}")))?;
        vad_session.set_cancel_token(cancel_token);

        let vad_opts = VadOptions {
            threshold: f64::from(cfg.threshold.clamp(0.1, 0.95)),
            min_speech_ms: cfg.min_speech_ms,
            min_silence_ms: cfg.min_silence_ms,
            speech_pad_ms: cfg.speech_pad_ms,
            max_speech_ms: cfg.max_speech_ms,
            ..VadOptions::default()
        };

        let result = vad_session.run(pcm, &vad_opts).map_err(|e| {
            if matches!(e, transcribe_cpp::Error::Aborted { .. }) {
                MeetupError::Cancelled
            } else {
                MeetupError::Engine(format!("VAD ошибка: {e}"))
            }
        })?;

        if result.segments.is_empty() {
            return Ok(build_fallback_windows(
                pcm,
                cfg.fallback_chunk_sec,
                cfg.fallback_shift_sec,
            ));
        }

        let max_len = pcm.len();
        let mut windows = Vec::with_capacity(result.segments.len());
        for seg in result.segments {
            let start = usize::try_from(seg.start_sample.max(0))
                .unwrap_or(0)
                .min(max_len);
            let end = usize::try_from(seg.end_sample.max(0))
                .unwrap_or(0)
                .min(max_len);
            if end.saturating_sub(start) >= 160 {
                windows.push((start, end));
            }
        }

        if windows.is_empty() {
            Ok(build_fallback_windows(
                pcm,
                cfg.fallback_chunk_sec,
                cfg.fallback_shift_sec,
            ))
        } else {
            Ok(windows)
        }
    }

    fn run_diarization(
        &mut self,
        job: &TranscribeJob,
        resolved: &ResolvedCompute,
        device_label: &str,
    ) -> AppResult<Vec<SpeakerInterval>> {
        let Some(diar_path) = job.diarize_model_path.as_deref() else {
            return Ok(Vec::new());
        };
        let channel = &job.channel;
        if !diar_path.is_file() {
            return Ok(Vec::new());
        }

        deliver(
            channel,
            TranscribeEvent::Stage {
                stage: "diarizing".to_string(),
                device_label: device_label.to_string(),
                notice: None,
            },
        );
        deliver(
            channel,
            TranscribeEvent::Progress {
                stage: "diarizing".to_string(),
                percent: 15.0,
                speed_xrt: None,
                device_label: device_label.to_string(),
            },
        );

        let diar_model = match self.ensure_model(ModelSlot::Diarize, diar_path, resolved) {
            Ok(m) => m,
            Err(_) if resolved.backend != Backend::Cpu => {
                let cpu_fallback = ResolvedCompute {
                    backend: Backend::Cpu,
                    device_label: "CPU".to_string(),
                    backend_kind: "cpu".to_string(),
                    registry_index: None,
                    fallback_notice: None,
                };
                self.ensure_model(ModelSlot::Diarize, diar_path, &cpu_fallback)?
            }
            Err(err) => return Err(err),
        };

        if !diar_model.roles().contains(Role::Diarize) {
            return Err(MeetupError::Model(
                "выбранный файл не поддерживает разделение спикеров".to_string(),
            ));
        }

        let n_threads = i32::try_from(job.cpu_threads.clamp(1, 32)).unwrap_or(4);
        let mut diar_session = diar_model
            .diarize_session_with(&DiarizeSessionOptions { n_threads })
            .map_err(|e| MeetupError::Engine(format!("сессия диаризации: {e}")))?;
        diar_session.set_cancel_token(&job.cancel_token);

        let raw_segments = diar_session
            .run(&job.pcm, &DiarizeOptions::default())
            .map_err(|e| {
                if matches!(e, transcribe_cpp::Error::Aborted { .. }) {
                    MeetupError::Cancelled
                } else {
                    MeetupError::Engine(format!("ошибка диаризации: {e}"))
                }
            })?;

        let mut intervals = Vec::with_capacity(raw_segments.len());
        for seg in raw_segments {
            intervals.push(SpeakerInterval {
                speaker_id: seg.speaker_id,
                start_ms: seg.t0_ms,
                end_ms: seg.t1_ms,
                confidence: if seg.p.is_finite() { seg.p } else { 1.0 },
            });
        }
        Ok(intervals)
    }

    fn ensure_model(
        &mut self,
        slot: ModelSlot,
        path: &Path,
        resolved: &ResolvedCompute,
    ) -> AppResult<Model> {
        let cache = match slot {
            ModelSlot::Asr => &mut self.asr,
            ModelSlot::Vad => &mut self.vad,
            ModelSlot::Diarize => &mut self.diarize,
        };

        if let Some(ref cached) = cache {
            if cached.path == path
                && cached.backend_kind == resolved.backend_kind
                && cached.registry_index == resolved.registry_index
            {
                return Ok(cached.model.clone());
            }
        }

        // Explicitly drop previous weights before loading replacement so VRAM is reclaimed first.
        *cache = None;

        let exact_device = resolved.registry_index.and_then(|idx| {
            transcribe_cpp::devices()
                .into_iter()
                .find(|d| d.index == Some(idx))
        });

        let options = ModelOptions {
            backend: resolved.backend,
            device: exact_device,
            no_mmap: false,
            metadata_only: false,
        };

        let model = Model::load_with(path, &options)
            .map_err(|e| MeetupError::Model(format!("не удалось загрузить модель: {e}")))?;

        *cache = Some(CachedModel {
            path: path.to_path_buf(),
            backend_kind: resolved.backend_kind.clone(),
            registry_index: resolved.registry_index,
            model: model.clone(),
        });

        Ok(model)
    }
}

#[derive(Clone, Copy)]
enum ModelSlot {
    Asr,
    Vad,
    Diarize,
}

struct VadWindowConfig {
    threshold: f32,
    min_speech_ms: i32,
    min_silence_ms: i32,
    speech_pad_ms: i32,
    max_speech_ms: i32,
    fallback_chunk_sec: usize,
    fallback_shift_sec: usize,
}

enum WindowFailure {
    KeepPrimarySegments,
    AbortAdditionalPass,
}

struct AsrPassParams<'a> {
    window_failure: WindowFailure,
    language: &'a str,
    decode_mode: DecodeMode,
    cpu_threads: u32,
    speaker_count_hint: Option<u32>,
    vocab_entries: &'a [VocabEntry],
    vocab_boost_strength: f32,
    whisper_ext: Option<WhisperRunOptions>,
    prefer_verbatim: bool,
}

struct AsrCallbacks<'a> {
    on_batch: &'a mut dyn FnMut(&[DialogueSegment]),
    on_progress: &'a mut dyn FnMut(f32, f32),
}

fn run_asr_pass_on_windows(
    asr_model: &Model,
    pcm: &[f32],
    windows: &[(usize, usize)],
    speaker_intervals: &[SpeakerInterval],
    params: &AsrPassParams<'_>,
    cancel_token: &NativeCancelToken,
    callbacks: AsrCallbacks<'_>,
) -> AppResult<Vec<DialogueSegment>> {
    let AsrCallbacks {
        on_batch,
        on_progress,
    } = callbacks;
    let prefix_trie = BpePrefixTrie::build(params.vocab_entries, params.vocab_boost_strength);
    let post_processor =
        VocabPostProcessor::compile(params.vocab_entries, params.vocab_boost_strength);

    let n_threads = i32::try_from(params.cpu_threads.clamp(1, 64)).unwrap_or(4);
    let mut session = asr_model
        .session_with(&SessionOptions {
            n_threads,
            ..SessionOptions::default()
        })
        .map_err(|e| MeetupError::Engine(format!("не удалось открыть сессию модели: {e}")))?;
    session.set_cancel_token(cancel_token);

    let mut run_options = RunOptions {
        timestamps: TimestampKind::Word,
        language: (params.language != "auto").then(|| params.language.to_string()),
        vocabulary: prefix_trie.decoder_vocabulary().to_vec(),
        ..RunOptions::default()
    };
    if params.decode_mode == DecodeMode::BeamSearch {
        // Disable speculative shortcut drafts for fuller exact decoding where supported.
        run_options.spec_k_drafts = 0;
    }
    if params.prefer_verbatim && asr_model.supports(Feature::TranscriptStyle) {
        run_options.transcript_style = TranscriptStyle::Verbatim;
    }
    if let Some(ref w_ext) = params.whisper_ext {
        run_options.family = Some(RunExtension::Whisper(w_ext.clone()));
    }

    let mut all_segments: Vec<DialogueSegment> = Vec::with_capacity(windows.len() * 2);
    let mut processed_samples: usize = 0;
    let total_window_samples: usize = windows
        .iter()
        .map(|&(s, e)| e.saturating_sub(s))
        .sum::<usize>()
        .max(1);
    let inference_start = Instant::now();
    let speakers = SpeakerTimeline::new(speaker_intervals);

    for &(start_sample, end_sample) in windows {
        if cancel_token.is_cancelled() {
            return Err(MeetupError::Cancelled);
        }

        let slice = pcm.get(start_sample..end_sample).ok_or_else(|| {
            MeetupError::Engine("границы окна выходят за пределы аудиопотока".into())
        })?;
        if slice.len() < 160 {
            continue;
        }

        let offset_ms = i64::try_from((start_sample as u64) / 16).unwrap_or(0);
        let transcript = match session.run(slice, &run_options) {
            Ok(t) => t,
            Err(transcribe_cpp::Error::Aborted { .. }) => {
                return Err(MeetupError::Cancelled);
            }
            Err(err) => {
                if matches!(params.window_failure, WindowFailure::AbortAdditionalPass) {
                    return Err(MeetupError::Engine(format!(
                        "ошибка распознавания окна {offset_ms} мс: {err}"
                    )));
                }
                tracing::warn!("ASR window error at {offset_ms}ms: {err}");
                continue;
            }
        };

        let raw_words = extract_timed_words(&transcript, offset_ms);
        let vocab_words = post_processor.apply(&raw_words);
        let aligned = speakers.align_owned(vocab_words, params.speaker_count_hint);

        if !aligned.is_empty() {
            on_batch(&aligned);
            all_segments.extend(aligned);
        }

        processed_samples = processed_samples.saturating_add(slice.len());
        let processed_sec = sample_duration(processed_samples).as_secs_f32();
        let pct = (processed_sec / sample_duration(total_window_samples).as_secs_f32() * 100.0)
            .clamp(0.0, 99.5);
        let elapsed_sec = inference_start.elapsed().as_secs_f32().max(0.05);
        let xrt = processed_sec / elapsed_sec;

        on_progress(pct, xrt);
    }

    Ok(all_segments)
}

fn format_active_device_label(model: &Model, resolved: &ResolvedCompute) -> String {
    if let Ok(dev) = model.device() {
        let kind = dev.kind.to_uppercase();
        if !dev.description.is_empty() {
            return format!("{} ({kind})", dev.description);
        }
        if !dev.name.is_empty() {
            return format!("{} ({kind})", dev.name);
        }
    }
    resolved.device_label.clone()
}

/// Extract word-level timed items from a `transcribe_cpp::Transcript`, falling back cleanly
/// to token- or segment-level splitting if a particular GGUF architecture omits word rows.
fn extract_timed_words(transcript: &transcribe_cpp::Transcript, offset_ms: i64) -> Vec<TimedWord> {
    if !transcript.words.is_empty() {
        let mut out = Vec::with_capacity(transcript.words.len());
        for w in &transcript.words {
            let trimmed = w.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            out.push(TimedWord {
                text: trimmed.to_string(),
                start_ms: offset_ms + w.t0_ms.max(0),
                end_ms: offset_ms + w.t1_ms.max(w.t0_ms),
                speaker_id: 1,
            });
        }
        return out;
    }

    if !transcript.segments.is_empty() {
        let mut out = Vec::new();
        for seg in &transcript.segments {
            let parts: Vec<&str> = seg.text.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }
            let seg_start = offset_ms + seg.t0_ms.max(0);
            let seg_end = offset_ms + seg.t1_ms.max(seg.t0_ms + 100);
            let span = (seg_end - seg_start).max(1);
            let count = i64::try_from(parts.len()).unwrap_or(1);
            for (idx, word) in parts.iter().enumerate() {
                let i = i64::try_from(idx).unwrap_or(0);
                let w_start = seg_start + (span * i) / count;
                let w_end = seg_start + (span * (i + 1)) / count;
                out.push(TimedWord {
                    text: (*word).to_string(),
                    start_ms: w_start,
                    end_ms: w_end.max(w_start + 1),
                    speaker_id: if seg.speaker_id > 0 {
                        seg.speaker_id
                    } else {
                        1
                    },
                });
            }
        }
        return out;
    }

    let trimmed = transcript.text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    trimmed
        .split_whitespace()
        .enumerate()
        .map(|(i, w)| {
            let idx_ms = i64::try_from(i).unwrap_or(0) * 350;
            TimedWord {
                text: w.to_string(),
                start_ms: offset_ms + idx_ms,
                end_ms: offset_ms + idx_ms + 320,
                speaker_id: 1,
            }
        })
        .collect()
}

/// Partition audio into configurable chunks snapping boundaries to lowest-energy quiet frames
/// when Silero VAD `.gguf` is not installed. Optional `shift_sec` offsets the first split so
/// multi-pass runs cut across different acoustic boundaries.
fn build_fallback_windows(pcm: &[f32], chunk_sec: usize, shift_sec: usize) -> Vec<(usize, usize)> {
    let total = pcm.len();
    if total == 0 {
        return Vec::new();
    }
    let chunk_samples = chunk_sec.max(5).saturating_mul(TARGET_SAMPLE_RATE as usize);
    if total <= chunk_samples {
        return vec![(0, total)];
    }

    let mut windows = Vec::with_capacity((total / chunk_samples) + 2);
    let mut start = 0_usize;
    let first_shift = shift_sec
        .min(chunk_sec.saturating_sub(4))
        .saturating_mul(TARGET_SAMPLE_RATE as usize);

    while start < total {
        let target_len = if start == 0 && first_shift > 0 {
            chunk_samples.saturating_sub(first_shift)
        } else {
            chunk_samples
        };
        let ideal_end = (start + target_len).min(total);
        if ideal_end == total {
            windows.push((start, total));
            break;
        }

        // Search +/- 2 seconds around `ideal_end` for the quietest 40ms frame.
        let search_lo = ideal_end
            .saturating_sub(TARGET_SAMPLE_RATE as usize * 2)
            .max(start + FALLBACK_MIN_CHUNK_SAMPLES);
        let search_hi = (ideal_end + TARGET_SAMPLE_RATE as usize * 2).min(total);
        let split_at = find_quietest_split(pcm, search_lo, search_hi);

        windows.push((start, split_at));
        start = split_at;
    }

    windows
}

fn sample_duration(samples: usize) -> std::time::Duration {
    // At 16 kHz every sample is exactly 62,500 ns. Split whole seconds first to avoid overflow.
    let samples = u64::try_from(samples).unwrap_or(u64::MAX);
    let rate = u64::from(TARGET_SAMPLE_RATE);
    let seconds = std::time::Duration::from_secs(samples / rate);
    seconds + std::time::Duration::from_nanos((samples % rate) * 1_000_000_000 / rate)
}

fn find_quietest_split(pcm: &[f32], lo: usize, hi: usize) -> usize {
    const FRAME: usize = 640; // 40 ms at 16 kHz
    let Some(region) = pcm.get(lo..hi) else {
        return hi.min(pcm.len());
    };
    if region.len() <= FRAME {
        return hi;
    }
    let (frames, _) = region.as_chunks::<FRAME>();
    frames
        .iter()
        .enumerate()
        .map(|(index, frame)| (index, frame.iter().map(|s| s * s).sum::<f32>()))
        .filter(|(_, energy)| energy.is_finite())
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map_or_else(
            || lo + region.len() / 2,
            |(index, _)| lo + index * FRAME + FRAME / 2,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_acknowledges_actual_worker_exit() -> anyhow::Result<()> {
        let engine = EngineHandle::spawn()?;
        assert!(engine.shutdown_confirmed(std::time::Duration::from_secs(2)));
        assert!(engine.unload_models().is_err());
        Ok(())
    }

    #[test]
    fn cached_audio_needs_both_project_and_source() {
        let audio = CachedAudio {
            project_id: "A".into(),
            media_path: "original.wav".into(),
            pcm: vec![0.0],
            speaker_intervals: vec![],
        };
        assert!(audio.matches("A", "original.wav"));
        assert!(!audio.matches("A", "replacement.wav"));
        assert!(!audio.matches("B", "original.wav"));
    }

    #[test]
    fn fallback_windowing_snaps_to_silence() -> Result<(), Box<dyn std::error::Error>> {
        // 35 seconds of tone with a silent gap at 24.5s..25.0s
        let sr = TARGET_SAMPLE_RATE as usize;
        let mut pcm = vec![0.5_f32; sr * 35];
        pcm.get_mut((sr * 24 + sr / 2)..(sr * 25))
            .ok_or("missing fixture range")?
            .fill(0.0);
        let windows = build_fallback_windows(&pcm, FALLBACK_CHUNK_SEC, 0);
        assert_eq!(windows.len(), 2);
        let split = windows.first().ok_or("no windows")?.1;
        assert!(split >= sr * 24 + sr / 2 && split <= sr * 25);
        Ok(())
    }

    #[test]
    fn pass_profiles_are_deterministic_and_complementary() -> Result<(), Box<dyn std::error::Error>>
    {
        let profiles = build_pass_profiles(5, 0.48, 0.65);
        let [first, second, third, _, last] = profiles.as_slice() else {
            return Err("expected exactly five profiles".into());
        };
        assert_eq!(first.pass_number, 2);
        assert_eq!(last.pass_number, 6);
        assert_eq!(first.decode_mode, DecodeMode::BeamSearch);
        assert!(first.vocab_boost_strength > 0.65);
        assert!(second.vad_threshold < first.vad_threshold);
        assert_ne!(second.fallback_chunk_sec, third.fallback_chunk_sec);
        Ok(())
    }
}
