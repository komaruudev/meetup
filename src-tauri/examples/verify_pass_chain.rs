//! Offline end-to-end check using two real local GGUFs, synthetic audio, and an isolated database.
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, ensure, Context, Result};
use meetup_lib::diarization::DialogueSegment;
use meetup_lib::engine::{build_pass_profiles, EngineHandle, MultiPassJob};
use meetup_lib::hardware::DevicePreference;
use meetup_lib::models::{resolve_pass_models, scan_models_dir};
use meetup_lib::storage::Storage;
use serde::Deserialize;
use tauri::ipc::{Channel, InvokeResponseBody};

#[derive(Deserialize)]
struct Message {
    event: String,
    data: Payload,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    project_id: String,
    message: Option<String>,
    warning: Option<String>,
    label: Option<String>,
    device_label: Option<String>,
}

fn wait_for_finish(rx: &mpsc::Receiver<InvokeResponseBody>, project_id: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let response = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        let message: Message = response.deserialize()?;
        ensure!(
            message.data.project_id == project_id,
            "unexpected project in IPC stream"
        );
        match message.event.as_str() {
            "completed" => {
                if let Some(warning) = message.data.warning {
                    return Err(anyhow!(warning));
                }
                return Ok(());
            }
            "failed" | "cancelled" => {
                return Err(anyhow!("worker stopped: {:?}", message.data.message))
            }
            "stage" => {
                if let (Some(label), Some(device)) = (message.data.label, message.data.device_label)
                {
                    println!("{label}: {device}");
                }
            }
            "progress" | "passCompleted" => {
                tracing::trace!(event = %message.event, "worker update");
            }
            other => return Err(anyhow!("unexpected worker event: {other}")),
        }
    }
}

fn main() -> Result<()> {
    // Match the shipped default: this offline CPU check must never touch a CUDA module.
    transcribe_cpp::init_backends_with(None::<&std::path::Path>, transcribe_cpp::BackendMask::CPU)?;
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .context("usage: verify_pass_chain MODEL_DIR FIRST.gguf SECOND.gguf")?,
    );
    ensure!(dir.is_dir(), "model directory does not exist");
    let ids = args
        .map(|arg| {
            arg.into_string()
                .map(Some)
                .map_err(|_| anyhow!("invalid model ID"))
        })
        .collect::<Result<Vec<_>>>()?;
    let [Some(first), Some(second)] = ids.as_slice() else {
        return Err(anyhow!("supply exactly two GGUF basenames"));
    };
    ensure!(
        first != second,
        "choose distinct models to exercise switching"
    );

    let scanned = scan_models_dir(&dir)?;
    let choices = resolve_pass_models(&scanned, None, Some(&ids), 2)?;
    let plan = build_pass_profiles(2, 0.48, 0.65)
        .into_iter()
        .zip(choices)
        .collect();
    let scratch = tempfile::tempdir()?;
    let storage = Storage::open(scratch.path().join("smoke.db"), &dir)?;
    let source = "synthetic-pcm.wav";
    let project =
        storage.create_project("synthetic", source, 4000, None, Some(first), Some("CPU"))?;
    let other = storage.create_project("other", "other.wav", 4000, None, None, None)?;
    let segment = DialogueSegment {
        id: "original".into(),
        speaker_id: 1,
        start_ms: 0,
        end_ms: 4000,
        text: "original transcript".into(),
        words: vec![],
    };
    storage.save_project_segments(&project.id, std::slice::from_ref(&segment))?;
    let worker = EngineHandle::spawn()?;
    let (tx, rx) = mpsc::channel();
    let channel = Channel::new(move |message| {
        tx.send(message)
            .map_err(|err| std::io::Error::other(err).into())
    });
    // A repeating synthetic tone, not a recording and not an ASR accuracy benchmark.
    let pattern: Vec<_> = (0_u16..80)
        .map(|phase| (f32::from(phase) * std::f32::consts::TAU / 80.0).sin() * 0.12)
        .collect();
    worker.submit_multipass(MultiPassJob {
        project_id: project.id.clone(),
        media_path: source.into(),
        pcm: Some(pattern.iter().copied().cycle().take(64000).collect()),
        fallback_speaker_intervals: vec![],
        total_passes: 3,
        plan,
        vad_model_path: None,
        speaker_count_hint: None,
        device_preference: DevicePreference::Cpu,
        cpu_threads: 2,
        unload_vram_after_run: true,
        language: "auto".into(),
        vocab_entries: vec![],
        cancel_token: transcribe_cpp::CancelToken::new(),
        storage: storage.clone(),
        channel,
    })?;
    wait_for_finish(&rx, &project.id)?;
    let result = storage
        .get_project(&project.id)?
        .context("missing synthetic project")?;
    ensure!(
        result.segments.as_slice() == std::slice::from_ref(&segment),
        "primary transcript changed"
    );
    ensure!(
        result.summary.model_name.as_deref() == Some(first),
        "primary model changed"
    );
    ensure!(
        storage.list_transcript_passes(&other.id)?.is_empty(),
        "another project was modified"
    );
    let [a, b] = result.passes.as_slice() else {
        return Err(anyhow!("expected two persisted passes"));
    };
    for (pass, number, model) in [(a, 2, first), (b, 3, second)] {
        ensure!(
            pass.pass_number == number && pass.params_summary.ends_with(&format!("GGUF: {model}")),
            "incorrect persisted provenance for pass {number}"
        );
        println!("pass {number} · {model} · CPU");
    }
    Ok(())
}
