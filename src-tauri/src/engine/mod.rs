use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use serde::Serialize;
use tauri::ipc::Channel;
use transcribe_cpp::{
    Backend, CancelToken as NativeCancelToken, DiarizeOptions, DiarizeSessionOptions, Model,
    ModelOptions, Role, RunOptions, SessionOptions, TimestampKind, VadOptions, VadSessionOptions,
};

use crate::diarization::{align_words_to_speakers, DialogueSegment, SpeakerInterval, TimedWord};
use crate::error::{AppResult, MeetupError};
use crate::hardware::{self, DevicePreference, ResolvedCompute};
use crate::media::TARGET_SAMPLE_RATE;
use crate::storage::{DecodeMode, Storage};
use crate::vocabulary::postprocess::VocabPostProcessor;
use crate::vocabulary::trie::BpePrefixTrie;
use crate::vocabulary::VocabEntry;

/// Fallback window size (25 seconds) when Silero VAD GGUF is not yet installed.
const FALLBACK_CHUNK_SAMPLES: usize = (TARGET_SAMPLE_RATE as usize) * 25;
/// Small minimum chunk length (1 second) to avoid degenerate slices.
const FALLBACK_MIN_CHUNK_SAMPLES: usize = TARGET_SAMPLE_RATE as usize;
/// Max VAD speech window duration fed to Orukeet/Parakeet TDT (28 seconds).
const VAD_MAX_SPEECH_MS: i32 = 28_000;

/// Real-time pipeline events streamed from Rust to Svelte 5 via `tauri::ipc::Channel`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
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

/// Complete job payload handed from the async command to the dedicated OS worker thread.
pub struct TranscribeJob {
    pub project_id: String,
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

enum WorkerMessage {
    Transcribe(Box<TranscribeJob>),
    UnloadModels,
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
                        WorkerMessage::UnloadModels => worker.unload_all(),
                    }
                }
            })
            .map_err(|e| {
                MeetupError::Engine(format!("не удалось запустить поток инференса: {e}"))
            })?;

        Ok(Self { tx })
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

    /// Explicitly release cached GPU/CPU model weights to free VRAM immediately.
    pub fn unload_models(&self) {
        let _ = self.tx.send(WorkerMessage::UnloadModels);
    }
}

struct CachedModel {
    path: PathBuf,
    backend_kind: String,
    registry_index: Option<usize>,
    model: Model,
}

/// State owned exclusively by the dedicated OS inference thread.
#[derive(Default)]
struct InferenceWorker {
    asr: Option<CachedModel>,
    vad: Option<CachedModel>,
    diarize: Option<CachedModel>,
}

impl InferenceWorker {
    fn unload_all(&mut self) {
        self.asr = None;
        self.vad = None;
        self.diarize = None;
    }

    #[allow(clippy::too_many_lines)]
    fn run_job(&mut self, job: TranscribeJob) {
        let wall_start = Instant::now();
        let total_samples = job.pcm.len();
        let audio_duration_ms = i64::try_from((total_samples as u64) / 16).unwrap_or(0);
        #[allow(clippy::cast_precision_loss)]
        let audio_duration_sec = (total_samples as f32) / (TARGET_SAMPLE_RATE as f32);

        let model_bytes = std::fs::metadata(&job.asr_model_path).map_or(0, |m| m.len());
        let hw = hardware::discover_hardware();
        let mut resolved =
            hardware::select_compute_device(&job.device_preference, model_bytes, &hw);

        let _ = job.channel.send(TranscribeEvent::Stage {
            stage: "loading_model".to_string(),
            device_label: resolved.device_label.clone(),
            notice: resolved.fallback_notice.clone(),
        });

        // 1. Load ASR model with transparent CPU fallback if GPU allocation fails.
        let asr_model = match self.ensure_model(ModelSlot::Asr, &job.asr_model_path, &resolved) {
            Ok(model) => model,
            Err(gpu_err) if resolved.backend != Backend::Cpu => {
                tracing::warn!("GPU model load failed, falling back to CPU: {gpu_err}");
                let fallback_notice =
                    Some("видеокарта не смогла загрузить модель — переключено на CPU".to_string());
                resolved = ResolvedCompute {
                    backend: Backend::Cpu,
                    device_label: format!("CPU ({} потоков)", job.cpu_threads),
                    backend_kind: "cpu".to_string(),
                    registry_index: None,
                    fallback_notice: fallback_notice.clone(),
                };
                let _ = job.channel.send(TranscribeEvent::Stage {
                    stage: "loading_model".to_string(),
                    device_label: resolved.device_label.clone(),
                    notice: fallback_notice,
                });
                match self.ensure_model(ModelSlot::Asr, &job.asr_model_path, &resolved) {
                    Ok(m) => m,
                    Err(cpu_err) => {
                        let _ = job.channel.send(TranscribeEvent::Failed {
                            project_id: job.project_id,
                            message: cpu_err.to_string(),
                        });
                        return;
                    }
                }
            }
            Err(err) => {
                let _ = job.channel.send(TranscribeEvent::Failed {
                    project_id: job.project_id,
                    message: err.to_string(),
                });
                return;
            }
        };

        let active_device_label = format_active_device_label(&asr_model, &resolved);
        let asr_file_name = job
            .asr_model_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string);

        let _ = job.storage.update_project_meta(
            &job.project_id,
            Some(audio_duration_ms),
            (job.language != "auto").then_some(job.language.as_str()),
            asr_file_name.as_deref(),
            Some(active_device_label.as_str()),
        );

        if job.cancel_token.is_cancelled() {
            let _ = job.channel.send(TranscribeEvent::Cancelled {
                project_id: job.project_id,
            });
            return;
        }

        // 2. VAD speech windowing (Silero VAD GGUF if installed, else energy-guided sliding windows).
        let windows = match self.compute_speech_windows(&job, &resolved) {
            Ok(w) => w,
            Err(MeetupError::Cancelled) => {
                let _ = job.channel.send(TranscribeEvent::Cancelled {
                    project_id: job.project_id,
                });
                return;
            }
            Err(err) => {
                tracing::warn!("VAD failed, falling back to fixed windows: {err}");
                build_fallback_windows(&job.pcm)
            }
        };

        // 3. Optional local speaker diarization (Sortformer / Nemotron 3 Diarization GGUF).
        let speaker_intervals = if job.diarization_enabled {
            match self.run_diarization(&job, &resolved, &active_device_label) {
                Ok(intervals) => intervals,
                Err(MeetupError::Cancelled) => {
                    let _ = job.channel.send(TranscribeEvent::Cancelled {
                        project_id: job.project_id,
                    });
                    return;
                }
                Err(err) => {
                    tracing::warn!("Diarization skipped due to error: {err}");
                    let _ = job.channel.send(TranscribeEvent::Stage {
                        stage: "transcribing".to_string(),
                        device_label: active_device_label.clone(),
                        notice: Some(format!("разделение спикеров пропущено: {err}")),
                    });
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        // 4. Prepare two-stage meetup vocabulary pipeline.
        let prefix_trie = BpePrefixTrie::build(&job.vocab_entries, job.vocab_boost_strength);
        let post_processor =
            VocabPostProcessor::compile(&job.vocab_entries, job.vocab_boost_strength);

        let n_threads = i32::try_from(job.cpu_threads.clamp(1, 64)).unwrap_or(4);
        let mut session = match asr_model.session_with(&SessionOptions {
            n_threads,
            ..SessionOptions::default()
        }) {
            Ok(s) => s,
            Err(err) => {
                let _ = job.channel.send(TranscribeEvent::Failed {
                    project_id: job.project_id,
                    message: format!("не удалось открыть сессию модели: {err}"),
                });
                return;
            }
        };
        session.set_cancel_token(&job.cancel_token);

        let mut run_options = RunOptions {
            timestamps: TimestampKind::Word,
            language: (job.language != "auto").then(|| job.language.clone()),
            vocabulary: prefix_trie.decoder_vocabulary().to_vec(),
            ..RunOptions::default()
        };
        if job.decode_mode == DecodeMode::BeamSearch {
            // Enable higher-accuracy speculative / beam-aligned decoding where supported.
            run_options.spec_k_drafts = 0;
        }

        let _ = job.channel.send(TranscribeEvent::Stage {
            stage: "transcribing".to_string(),
            device_label: active_device_label.clone(),
            notice: None,
        });

        let mut all_segments: Vec<DialogueSegment> = Vec::with_capacity(windows.len() * 2);
        let mut processed_samples: usize = 0;
        let total_window_samples: usize = windows
            .iter()
            .map(|&(s, e)| e.saturating_sub(s))
            .sum::<usize>()
            .max(1);
        let inference_start = Instant::now();

        for (start_sample, end_sample) in windows {
            if job.cancel_token.is_cancelled() {
                let _ = job.channel.send(TranscribeEvent::Cancelled {
                    project_id: job.project_id,
                });
                if job.unload_vram_after_run {
                    self.unload_all();
                }
                return;
            }

            let slice = &job.pcm[start_sample..end_sample];
            if slice.len() < 160 {
                continue;
            }

            let offset_ms = i64::try_from((start_sample as u64) / 16).unwrap_or(0);
            let transcript = match session.run(slice, &run_options) {
                Ok(t) => t,
                Err(transcribe_cpp::Error::Aborted { .. }) => {
                    let _ = job.channel.send(TranscribeEvent::Cancelled {
                        project_id: job.project_id,
                    });
                    if job.unload_vram_after_run {
                        self.unload_all();
                    }
                    return;
                }
                Err(err) => {
                    tracing::warn!("ASR window error at {offset_ms}ms: {err}");
                    continue;
                }
            };

            let raw_words = extract_timed_words(&transcript, offset_ms);
            let vocab_words = post_processor.apply(&raw_words);
            let aligned =
                align_words_to_speakers(&vocab_words, &speaker_intervals, job.speaker_count_hint);

            if !aligned.is_empty() {
                let _ = job.channel.send(TranscribeEvent::SegmentBatch {
                    segments: aligned.clone(),
                });
                all_segments.extend(aligned);
            }

            processed_samples = processed_samples.saturating_add(slice.len());
            #[allow(clippy::cast_precision_loss)]
            let pct = ((processed_samples as f32) / (total_window_samples as f32) * 100.0)
                .clamp(0.0, 99.5);
            let elapsed_sec = inference_start.elapsed().as_secs_f32().max(0.05);
            #[allow(clippy::cast_precision_loss)]
            let processed_sec = (processed_samples as f32) / (TARGET_SAMPLE_RATE as f32);
            let xrt = processed_sec / elapsed_sec;

            let _ = job.channel.send(TranscribeEvent::Progress {
                stage: "transcribing".to_string(),
                percent: pct,
                speed_xrt: Some(xrt),
                device_label: active_device_label.clone(),
            });
        }

        // Persist finalized transcript into SQLite + FTS5.
        if let Err(err) = job
            .storage
            .save_project_segments(&job.project_id, &all_segments)
        {
            tracing::error!("failed to persist segments: {err}");
        }

        let total_elapsed = wall_start.elapsed().as_secs_f32().max(0.05);
        let overall_xrt = audio_duration_sec / total_elapsed;

        if job.unload_vram_after_run && resolved.backend != Backend::Cpu {
            self.unload_all();
        }

        let _ = job.channel.send(TranscribeEvent::Completed {
            project_id: job.project_id,
            total_segments: all_segments.len(),
            duration_ms: audio_duration_ms,
            speed_xrt: overall_xrt,
            device_label: active_device_label,
        });
    }

    fn compute_speech_windows(
        &mut self,
        job: &TranscribeJob,
        resolved: &ResolvedCompute,
    ) -> AppResult<Vec<(usize, usize)>> {
        let Some(ref vad_path) = job.vad_model_path else {
            return Ok(build_fallback_windows(&job.pcm));
        };
        if !vad_path.is_file() {
            return Ok(build_fallback_windows(&job.pcm));
        }

        // Silero VAD is tiny (1.2 MB) and runs ultra-fast on CPU without consuming GPU VRAM.
        let vad_compute = ResolvedCompute {
            backend: Backend::Cpu,
            device_label: "CPU".to_string(),
            backend_kind: "cpu".to_string(),
            registry_index: None,
            fallback_notice: None,
        };
        let _ = resolved;
        let vad_model = self.ensure_model(ModelSlot::Vad, vad_path, &vad_compute)?;
        if !vad_model.roles().contains(Role::Vad) {
            return Ok(build_fallback_windows(&job.pcm));
        }

        let n_threads = i32::try_from(job.cpu_threads.clamp(1, 8)).unwrap_or(2);
        let mut vad_session = vad_model
            .vad_session_with(&VadSessionOptions { n_threads })
            .map_err(|e| MeetupError::Engine(format!("VAD сессия: {e}")))?;
        vad_session.set_cancel_token(&job.cancel_token);

        let vad_opts = VadOptions {
            threshold: f64::from(job.vad_threshold.clamp(0.1, 0.95)),
            min_speech_ms: 250,
            min_silence_ms: 300,
            speech_pad_ms: 120,
            max_speech_ms: VAD_MAX_SPEECH_MS,
            ..VadOptions::default()
        };

        let result = vad_session.run(&job.pcm, &vad_opts).map_err(|e| {
            if matches!(e, transcribe_cpp::Error::Aborted { .. }) {
                MeetupError::Cancelled
            } else {
                MeetupError::Engine(format!("VAD ошибка: {e}"))
            }
        })?;

        if result.segments.is_empty() {
            return Ok(build_fallback_windows(&job.pcm));
        }

        let max_len = job.pcm.len();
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
            Ok(build_fallback_windows(&job.pcm))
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
        let Some(ref diar_path) = job.diarize_model_path else {
            return Ok(Vec::new());
        };
        if !diar_path.is_file() {
            return Ok(Vec::new());
        }

        let _ = job.channel.send(TranscribeEvent::Stage {
            stage: "diarizing".to_string(),
            device_label: device_label.to_string(),
            notice: None,
        });
        let _ = job.channel.send(TranscribeEvent::Progress {
            stage: "diarizing".to_string(),
            percent: 15.0,
            speed_xrt: None,
            device_label: device_label.to_string(),
        });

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

/// Partition audio into ~25-second chunks snapping boundaries to lowest-energy quiet frames
/// when Silero VAD `.gguf` is not installed.
fn build_fallback_windows(pcm: &[f32]) -> Vec<(usize, usize)> {
    let total = pcm.len();
    if total == 0 {
        return Vec::new();
    }
    if total <= FALLBACK_CHUNK_SAMPLES {
        return vec![(0, total)];
    }

    let mut windows = Vec::with_capacity((total / FALLBACK_CHUNK_SAMPLES) + 2);
    let mut start = 0_usize;

    while start < total {
        let ideal_end = (start + FALLBACK_CHUNK_SAMPLES).min(total);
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

fn find_quietest_split(pcm: &[f32], lo: usize, hi: usize) -> usize {
    const FRAME: usize = 640; // 40 ms at 16 kHz
    if hi <= lo + FRAME {
        return hi;
    }

    let mut best_pos = (lo + hi) / 2;
    let mut best_energy = f32::MAX;
    let mut cursor = lo;

    while cursor + FRAME <= hi {
        let energy: f32 = pcm[cursor..cursor + FRAME].iter().map(|s| s * s).sum();
        if energy < best_energy {
            best_energy = energy;
            best_pos = cursor + FRAME / 2;
        }
        cursor += FRAME;
    }

    best_pos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_windowing_snaps_to_silence() {
        // 35 seconds of tone with a silent gap at 24.5s..25.0s
        let sr = TARGET_SAMPLE_RATE as usize;
        let mut pcm = vec![0.5_f32; sr * 35];
        for s in &mut pcm[(sr * 24 + sr / 2)..(sr * 25)] {
            *s = 0.0;
        }
        let windows = build_fallback_windows(&pcm);
        assert_eq!(windows.len(), 2);
        let split = windows[0].1;
        assert!(split >= sr * 24 + sr / 2 && split <= sr * 25);
    }
}
