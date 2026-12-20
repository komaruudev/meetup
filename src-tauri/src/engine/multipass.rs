use super::{
    build_fallback_windows, format_active_device_label, run_asr_pass_on_windows, AsrCallbacks,
    AsrPassParams, CachedAudio, InferenceWorker, MultiPassEvent, MultiPassJob, PassProfile,
    VadWindowConfig,
};
use crate::commands::deliver;
use crate::diarization::DialogueSegment;
use crate::error::{AppResult, MeetupError};
use crate::export::write_multipass_bundle;
use crate::models::PassModel;
use transcribe_cpp::{Feature, WhisperRunOptions};

impl InferenceWorker {
    pub(super) fn run_multipass_job(&mut self, mut job: MultiPassJob) {
        let mut started = false;
        let result = self.run_pass_plan(&mut job, &mut started);
        if job.unload_vram_after_run && started {
            self.unload_accelerated();
        }
        let event = match result {
            Ok(()) => {
                let (bundle_path, warning) = match job.finish_bundle() {
                    Ok(path) => (Some(path), None),
                    Err(err) => (
                        None,
                        Some(format!("прогоны сохранены, но общий файл не готов: {err}")),
                    ),
                };
                MultiPassEvent::Completed {
                    total_passes: job.total_passes,
                    project_id: job.project_id,
                    bundle_path,
                    warning,
                }
            }
            Err(MeetupError::Cancelled) => MultiPassEvent::Cancelled {
                project_id: job.project_id,
            },
            Err(err) => MultiPassEvent::Failed {
                project_id: job.project_id,
                message: err.to_string(),
            },
        };
        deliver(&job.channel, event);
    }

    fn run_pass_plan(&mut self, job: &mut MultiPassJob, started: &mut bool) -> AppResult<()> {
        job.check_cancelled()?;
        let previous = self.cached_audio.take();
        let audio = match (job.pcm.take(), previous) {
            (Some(pcm), last) => {
                let speaker_intervals = last
                    .filter(|a| {
                        a.matches(&job.project_id, &job.media_path)
                            && !a.speaker_intervals.is_empty()
                    })
                    .map_or_else(
                        || std::mem::take(&mut job.fallback_speaker_intervals),
                        |a| a.speaker_intervals,
                    );
                CachedAudio {
                    project_id: job.project_id.clone(),
                    media_path: job.media_path.clone(),
                    pcm,
                    speaker_intervals,
                }
            }
            (None, Some(audio))
                if audio.matches(&job.project_id, &job.media_path) && !audio.pcm.is_empty() =>
            {
                audio
            }
            (None, other) => {
                self.cached_audio = other;
                return Err(MeetupError::Media("аудиопоток не найден в кэше".into()));
            }
        };
        let result = self.stage_passes(job, &audio, started);
        self.cached_audio = Some(audio);
        result
    }

    fn stage_passes(
        &mut self,
        job: &MultiPassJob,
        audio: &CachedAudio,
        started: &mut bool,
    ) -> AppResult<()> {
        let mut staged = job.storage.stage_transcript_passes()?;
        for (profile, model) in &job.plan {
            job.check_cancelled()?;
            let reuse = *started;
            *started = true;
            let segments = self.recognize_pass(job, audio, profile, model, reuse)?;
            job.check_cancelled()?;
            let provenance = format!("{} · GGUF: {}", profile.params_summary, model.file_name);
            staged.push(
                i32::from(profile.pass_number),
                &profile.label,
                &provenance,
                &segments,
            )?;
        }
        job.check_cancelled()?;
        staged.publish(
            &job.project_id,
            &job.media_path,
            i32::from(job.total_passes),
        )
    }

    fn recognize_pass(
        &mut self,
        job: &MultiPassJob,
        audio: &CachedAudio,
        profile: &PassProfile,
        model: &PassModel,
        reuse: bool,
    ) -> AppResult<Vec<DialogueSegment>> {
        let pass_number = profile.pass_number;
        let label = format!(
            "прогон {pass_number} из {}: {} · {}",
            job.total_passes, profile.label, model.file_name
        );
        let (asr, device) = self.load_asr_with_fallback(
            &model.path,
            &job.device_preference,
            job.cpu_threads,
            reuse,
            |device, notice| {
                job.stage(pass_number, &label, "loading_model", device, notice);
            },
        )?;
        job.check_cancelled()?;
        let device_label = format_active_device_label(&asr, &device);
        job.stage(pass_number, &label, "transcribing", &device_label, None);
        let cfg = VadWindowConfig {
            threshold: profile.vad_threshold,
            min_speech_ms: profile.vad_min_speech_ms,
            min_silence_ms: profile.vad_min_silence_ms,
            speech_pad_ms: profile.vad_speech_pad_ms,
            max_speech_ms: profile.vad_max_speech_ms,
            fallback_chunk_sec: profile.fallback_chunk_sec,
            fallback_shift_sec: profile.fallback_shift_sec,
        };
        let windows = match self.compute_speech_windows_with(
            &audio.pcm,
            job.vad_model_path.as_deref(),
            job.cpu_threads,
            &job.cancel_token,
            &cfg,
        ) {
            Ok(windows) => windows,
            Err(MeetupError::Cancelled) => return Err(MeetupError::Cancelled),
            Err(err) => {
                tracing::warn!(
                    pass_number,
                    "VAD failed; using shifted fallback windows: {err}"
                );
                build_fallback_windows(&audio.pcm, cfg.fallback_chunk_sec, cfg.fallback_shift_sec)
            }
        };
        let whisper_ext = (asr.arch().eq_ignore_ascii_case("whisper")
            || asr.supports(Feature::TemperatureFallback))
        .then(|| WhisperRunOptions {
            temperature: Some(profile.whisper_temperature),
            temperature_inc: Some(profile.whisper_temperature_inc),
            no_speech_thold: Some(profile.whisper_no_speech_thold),
            logprob_thold: Some(profile.whisper_logprob_thold),
            ..WhisperRunOptions::default()
        });
        let params = AsrPassParams {
            window_failure: super::WindowFailure::AbortAdditionalPass,
            language: &job.language,
            decode_mode: profile.decode_mode,
            cpu_threads: job.cpu_threads,
            speaker_count_hint: job.speaker_count_hint,
            vocab_entries: &job.vocab_entries,
            vocab_boost_strength: profile.vocab_boost_strength,
            prefer_verbatim: profile.prefer_verbatim,
            whisper_ext,
        };
        run_asr_pass_on_windows(
            &asr,
            &audio.pcm,
            &windows,
            &audio.speaker_intervals,
            &params,
            &job.cancel_token,
            AsrCallbacks {
                on_batch: &mut |_| {},
                on_progress: &mut |percent, speed| {
                    deliver(
                        &job.channel,
                        MultiPassEvent::Progress {
                            project_id: job.project_id.clone(),
                            pass_number,
                            total_passes: job.total_passes,
                            percent,
                            speed_xrt: Some(speed),
                            label: label.clone(),
                            device_label: device_label.clone(),
                        },
                    );
                },
            },
        )
    }
}

impl MultiPassJob {
    fn check_cancelled(&self) -> AppResult<()> {
        if self.cancel_token.is_cancelled() {
            Err(MeetupError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn stage(
        &self,
        pass_number: u8,
        label: &str,
        stage: &str,
        device_label: &str,
        notice: Option<String>,
    ) {
        deliver(
            &self.channel,
            MultiPassEvent::Stage {
                project_id: self.project_id.clone(),
                pass_number,
                total_passes: self.total_passes,
                stage: stage.to_string(),
                label: label.to_string(),
                device_label: device_label.to_string(),
                notice,
            },
        );
    }

    fn finish_bundle(&self) -> AppResult<String> {
        let detail = self
            .storage
            .get_project(&self.project_id)?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".into()))?;
        let path = write_multipass_bundle(
            &self.storage.bundles_dir(),
            &detail,
            &detail.passes,
            &self.vocab_entries,
        )?;
        for pass in detail.passes {
            deliver(
                &self.channel,
                MultiPassEvent::PassCompleted {
                    project_id: self.project_id.clone(),
                    pass,
                },
            );
        }
        Ok(path.to_string_lossy().into_owned())
    }
}
