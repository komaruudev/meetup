use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use num_traits::ToPrimitive;
use serde::Serialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::error::{AppResult, MeetupError};

/// Target sample rate expected by Orukeet, Silero VAD, and Sortformer (16 kHz mono).
pub const TARGET_SAMPLE_RATE: u32 = 16_000;
/// Cap pre-allocation to 4 hours of 16 kHz mono audio (~920 MB) to guard against bogus metadata.
const MAX_PREALLOC_SAMPLES: usize = 16_000 * 60 * 60 * 4;
/// Windows `CREATE_NO_WINDOW` flag to suppress flashing console windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Detection result for local `ffmpeg` and `ffprobe` binaries.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub found: bool,
    pub ffmpeg_path: Option<String>,
    pub ffprobe_path: Option<String>,
    pub version: Option<String>,
}

/// Apply platform-specific hidden window flags on Windows.
fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn is_local_absolute_path(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Validate a path picked for an existing recording without opening the media stream.
///
/// # Errors
/// Returns an error for a remote, missing, non-regular or unsupported file.
pub fn validate_relinked_media(path: &Path) -> AppResult<()> {
    const EXTENSIONS: &[&str] = &[
        "mp4", "mkv", "mov", "webm", "avi", "m4v", "mp3", "wav", "m4a", "flac", "ogg", "opus",
    ];
    if !is_local_absolute_path(path) {
        return Err(MeetupError::InvalidInput(
            "укажите локальный файл записи".to_string(),
        ));
    }
    let has_supported_extension = |candidate: &Path| {
        candidate
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|extension| {
                EXTENSIONS
                    .iter()
                    .any(|allowed| extension.eq_ignore_ascii_case(allowed))
            })
    };
    if !has_supported_extension(path) {
        return Err(MeetupError::InvalidInput(
            "формат файла записи не поддерживается".to_string(),
        ));
    }
    let resolved = std::fs::canonicalize(path)
        .map_err(|_| MeetupError::InvalidInput("файл записи не найден".to_string()))?;
    if !has_supported_extension(&resolved) {
        return Err(MeetupError::InvalidInput(
            "формат файла записи не поддерживается".to_string(),
        ));
    }
    if !is_local_absolute_path(&resolved) || !resolved.metadata()?.is_file() {
        return Err(MeetupError::InvalidInput(
            "укажите обычный локальный файл записи".to_string(),
        ));
    }
    Ok(())
}

/// Detect local `FFmpeg` and its optional `FFprobe` companion within a shared time budget.
pub async fn detect_ffmpeg(custom_path: Option<&str>) -> FfmpegStatus {
    const DETECTION_BUDGET: Duration = Duration::from_secs(8);
    let deadline = Instant::now() + DETECTION_BUDGET;
    for candidate in build_ffmpeg_candidates(custom_path) {
        if let Some(version) = executable_version(&candidate, deadline).await {
            let ffprobe = resolve_ffprobe_sibling(&candidate, deadline).await;
            return FfmpegStatus {
                found: true,
                ffmpeg_path: Some(candidate.to_string_lossy().into_owned()),
                ffprobe_path: ffprobe.map(|p| p.to_string_lossy().into_owned()),
                version: Some(version),
            };
        }
    }
    FfmpegStatus::default()
}

async fn executable_version(executable: &Path, deadline: Instant) -> Option<String> {
    const CANDIDATE_BUDGET: Duration = Duration::from_secs(2);
    let budget = deadline
        .saturating_duration_since(Instant::now())
        .min(CANDIDATE_BUDGET);
    if budget.is_zero() {
        return None;
    }
    let mut command = Command::new(executable);
    command
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    configure_hidden_command(&mut command);
    let (status, data) = collect_probe_output(command.spawn().ok()?, budget)
        .await
        .ok()?;
    status.success().then(|| {
        String::from_utf8_lossy(&data)
            .lines()
            .next()
            .unwrap_or("ffmpeg")
            .trim()
            .to_string()
    })
}

fn build_ffmpeg_candidates(custom_path: Option<&str>) -> Vec<PathBuf> {
    let mut list = Vec::with_capacity(3);
    if let Some(custom) = custom_path {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            list.push(PathBuf::from(trimmed));
        }
    }
    #[cfg(windows)]
    list.push(PathBuf::from("ffmpeg.exe"));
    list.push(PathBuf::from("ffmpeg"));
    list
}

async fn resolve_ffprobe_sibling(ffmpeg: &Path, deadline: Instant) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    if let Some(parent) = ffmpeg
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let sibling = parent.join(name);
        let budget = deadline.saturating_duration_since(Instant::now());
        if !budget.is_zero()
            && matches!(
                tokio::time::timeout(budget, tokio::fs::metadata(&sibling)).await,
                Ok(Ok(metadata)) if metadata.is_file()
            )
        {
            return Some(sibling);
        }
    }
    let fallback = PathBuf::from(name);
    executable_version(&fallback, deadline)
        .await
        .map(|_| fallback)
}

const FFPROBE_BUDGET: Duration = Duration::from_secs(10);

async fn collect_probe_output(
    mut child: tokio::process::Child,
    budget: Duration,
) -> AppResult<(std::process::ExitStatus, Vec<u8>)> {
    let pipe = child
        .stdout
        .take()
        .ok_or_else(|| MeetupError::Media("не удалось открыть поток ffprobe".to_string()))?;
    let mut pipe = pipe.take(4096);
    let mut output = Vec::with_capacity(64);
    let result = tokio::time::timeout(budget, async {
        tokio::try_join!(pipe.read_to_end(&mut output), child.wait())
    })
    .await;
    match result {
        Ok(Ok((_, status))) => Ok((status, output)),
        other => {
            drop(pipe);
            let error = if let Ok(Err(error)) = other {
                MeetupError::Media(format!("не удалось прочитать вывод ffprobe: {error}"))
            } else {
                MeetupError::Media("ffprobe не ответил вовремя".to_string())
            };
            Err(terminate_after_error(&mut child, error).await)
        }
    }
}

/// Preserve the original cancellation/pipe error unless process cleanup also failed.
async fn terminate_after_error(
    child: &mut tokio::process::Child,
    operation: MeetupError,
) -> MeetupError {
    let cleanup = async {
        if child.try_wait()?.is_none() {
            if let Err(error) = child.kill().await {
                // A child may exit between try_wait and kill.
                if child.try_wait()?.is_none() {
                    return Err(error);
                }
            }
        }
        Ok(())
    }
    .await;
    match cleanup {
        Ok(()) => operation,
        Err(error) => MeetupError::Media(format!(
            "{operation}; не удалось завершить процесс: {error}"
        )),
    }
}

/// Probe media container duration in milliseconds via `ffprobe` (hidden process on Windows).
///
/// # Errors
/// Returns [`MeetupError::Media`] if `ffprobe` fails or returns an unparseable duration.
pub async fn probe_duration_ms(ffprobe_path: &str, media_path: impl AsRef<Path>) -> AppResult<u64> {
    let mut cmd = Command::new(ffprobe_path);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(media_path.as_ref())
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    configure_hidden_command(&mut cmd);

    let child = cmd
        .spawn()
        .map_err(|e| MeetupError::Media(format!("не удалось запустить ffprobe: {e}")))?;

    let (status, stdout) = collect_probe_output(child, FFPROBE_BUDGET).await?;

    if !status.success() {
        return Err(MeetupError::Media(
            "ffprobe не смог определить длительность файла".to_string(),
        ));
    }

    let text = String::from_utf8_lossy(&stdout);
    let secs: f64 = text
        .trim()
        .parse()
        .map_err(|_| MeetupError::Media(format!("некорректная длительность: {}", text.trim())))?;

    if !secs.is_finite() || secs <= 0.0 {
        return Err(MeetupError::Media(
            "файл не содержит допустимой длительности".to_string(),
        ));
    }

    (secs * 1000.0)
        .round()
        .to_u64()
        .ok_or_else(|| MeetupError::Media("длительность не помещается в миллисекунды".into()))
}

async fn with_ffmpeg_cancellation<T>(
    cancel: &CancellationToken,
    operation: impl Future<Output = AppResult<T>>,
) -> AppResult<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(MeetupError::Cancelled),
        result = operation => result,
    }
}

async fn drain_ffmpeg_stderr<R: tokio::io::AsyncRead + Unpin>(
    stderr: Option<R>,
) -> AppResult<String> {
    const MAX_DIAGNOSTIC_BYTES: u16 = 16 * 1024;
    let Some(mut pipe) = stderr else {
        return Ok(String::new());
    };
    let mut captured = Vec::with_capacity(usize::from(MAX_DIAGNOSTIC_BYTES));
    (&mut pipe)
        .take(u64::from(MAX_DIAGNOSTIC_BYTES))
        .read_to_end(&mut captured)
        .await?;
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(String::from_utf8_lossy(&captured).trim().to_string())
}

/// Extract audio directly from any video/audio container into a pre-allocated 16 kHz mono `Vec<f32>`
/// by streaming raw `f32le` PCM from `ffmpeg` stdout with zero temporary WAV files on disk.
///
/// # Errors
/// Returns [`MeetupError::Media`] on `ffmpeg` failure or [`MeetupError::Cancelled`] if cancelled.
pub async fn extract_audio_pcm_16k<F>(
    ffmpeg_path: &str,
    media_path: impl AsRef<Path>,
    estimated_duration_ms: Option<u64>,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> AppResult<Vec<f32>>
where
    F: FnMut(u64, Option<u64>),
{
    let media_ref = media_path.as_ref();
    let exists = with_ffmpeg_cancellation(cancel, async {
        Ok(tokio::fs::metadata(media_ref)
            .await
            .is_ok_and(|metadata| metadata.is_file()))
    })
    .await?;
    if !exists {
        return Err(MeetupError::Media(format!(
            "файл не найден: {}",
            media_ref.display()
        )));
    }

    let mut cmd = Command::new(ffmpeg_path);
    cmd.arg("-nostdin")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(media_ref)
        .args([
            "-vn", "-sn", "-dn", "-ar", "16000", "-ac", "1", "-f", "f32le", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_hidden_command(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| MeetupError::Media(format!("не удалось запустить ffmpeg: {e}")))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| MeetupError::Media("не удалось открыть поток stdout у ffmpeg".into()))?;
    let stderr = child.stderr.take();

    let initial_cap = estimated_duration_ms.map_or(16_000 * 60, |ms| {
        let est = usize::try_from(ms.saturating_mul(16)).unwrap_or(MAX_PREALLOC_SAMPLES);
        est.clamp(16_000, MAX_PREALLOC_SAMPLES)
    });
    let mut samples = Vec::with_capacity(initial_cap);
    let mut decoder = F32LeStreamDecoder::default();
    let mut chunk = Vec::with_capacity(64 * 1024);
    let mut last_emit = Instant::now();

    // Poll both pipes together. Dropping either future on cancellation also drops its pipe.
    let extract = async {
        let read_audio = async {
            loop {
                chunk.clear();
                let read_len = stdout.read_buf(&mut chunk).await?;
                if read_len == 0 {
                    break;
                }
                decoder.push_bytes(&chunk, &mut samples);
                if last_emit.elapsed() >= Duration::from_millis(100) {
                    let extracted_ms =
                        (samples.len() as u64) / u64::from(TARGET_SAMPLE_RATE / 1000);
                    on_progress(extracted_ms, estimated_duration_ms);
                    last_emit = Instant::now();
                }
            }
            Ok(child.wait().await?)
        };
        tokio::try_join!(read_audio, drain_ffmpeg_stderr(stderr))
    };

    let (status, stderr_msg) = match with_ffmpeg_cancellation(cancel, extract).await {
        Ok(output) => output,
        Err(error) => {
            drop(stdout);
            return Err(terminate_after_error(&mut child, error).await);
        }
    };

    if !status.success() {
        let detail = if stderr_msg.is_empty() {
            format!("ffmpeg завершился с кодом {status}")
        } else {
            format!("ffmpeg: {stderr_msg}")
        };
        return Err(MeetupError::Media(detail));
    }

    let extracted_ms = (samples.len() as u64) / u64::from(TARGET_SAMPLE_RATE / 1000);
    on_progress(extracted_ms, estimated_duration_ms.or(Some(extracted_ms)));

    if samples.is_empty() {
        return Err(MeetupError::Media(
            "в файле не обнаружена звуковая дорожка".to_string(),
        ));
    }

    Ok(samples)
}

/// Incremental byte-to-`f32` little-endian stream decoder that preserves 1..3 byte remainders across reads.
#[derive(Default)]
struct F32LeStreamDecoder {
    tail: [u8; 4],
    tail_len: usize,
}

impl F32LeStreamDecoder {
    fn push_bytes(&mut self, mut input: &[u8], out: &mut Vec<f32>) {
        if self.tail_len != 0 {
            let mut available = input.iter();
            for slot in self.tail.iter_mut().skip(self.tail_len) {
                let Some(&byte) = available.next() else {
                    return;
                };
                *slot = byte;
                self.tail_len += 1;
            }
            out.push(sanitize_sample(f32::from_le_bytes(self.tail)));
            input = available.as_slice();
        }
        while let Some((frame, rest)) = input.split_first_chunk::<4>() {
            out.push(sanitize_sample(f32::from_le_bytes(*frame)));
            input = rest;
        }
        for (slot, &byte) in self.tail.iter_mut().zip(input) {
            *slot = byte;
        }
        self.tail_len = input.len();
    }
}

#[inline]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32le_decoder_handles_unaligned_chunk_boundaries() -> Result<(), Box<dyn std::error::Error>>
    {
        let expected = [0.25_f32, -0.5_f32, 0.75_f32, 0.0_f32, 1.0_f32];
        let mut raw = Vec::with_capacity(expected.len() * 4);
        for val in expected {
            raw.extend_from_slice(&val.to_le_bytes());
        }

        let mut decoder = F32LeStreamDecoder::default();
        let mut out = Vec::with_capacity(expected.len());

        // Split deliberately across awkward 3-byte, 2-byte, 5-byte boundaries.
        let mut rest = raw.as_slice();
        for len in [3, 2, 5] {
            let (chunk, tail) = rest.split_at_checked(len).ok_or("short PCM fixture")?;
            decoder.push_bytes(chunk, &mut out);
            rest = tail;
        }
        decoder.push_bytes(rest, &mut out);

        assert_eq!(out.len(), expected.len());
        for (a, b) in out.iter().zip(expected.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
        Ok(())
    }
}

#[cfg(test)]
mod relink_tests {
    use super::*;

    #[test]
    fn ffprobe_wait_fixture() {
        if std::env::var_os("MEETUP_TEST_STALLED_PROBE").is_some() {
            std::thread::sleep(Duration::from_secs(20));
        }
    }

    #[tokio::test]
    async fn duration_probe_times_out_a_silent_process() -> AppResult<()> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["--exact", "media::relink_tests::ffprobe_wait_fixture"])
            .env("MEETUP_TEST_STALLED_PROBE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        configure_hidden_command(&mut command);
        let child = command.spawn()?;
        let result = collect_probe_output(child, Duration::from_millis(100)).await;
        assert!(matches!(result, Err(MeetupError::Media(_))));
        Ok(())
    }

    #[tokio::test]
    async fn stderr_drain_keeps_only_a_bounded_prefix() -> AppResult<()> {
        let data = vec![b'x'; 40 * 1024];
        let mut input = data.as_slice();
        let captured = drain_ffmpeg_stderr(Some(&mut input)).await?;
        assert_eq!(captured.len(), 16 * 1024);
        assert_eq!(input, b"");
        Ok(())
    }

    #[tokio::test]
    async fn cancellation_interrupts_an_in_flight_silent_pipe() {
        let (mut reader, _writer) = tokio::io::duplex(16);
        let token = CancellationToken::new();
        let mut buffer = [0_u8; 4];
        let pending =
            with_ffmpeg_cancellation(&token, async { Ok(reader.read(&mut buffer).await?) });
        tokio::pin!(pending);

        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut pending)
                .await
                .is_err()
        );
        token.cancel();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), &mut pending).await,
            Ok(Err(MeetupError::Cancelled))
        ));
    }

    #[test]
    fn relink_requires_an_existing_absolute_supported_regular_file() -> AppResult<()> {
        let directory = tempfile::tempdir()?;
        let recording = directory.path().join("recording.MP4");
        let text = directory.path().join("notes.txt");
        let fake_file = directory.path().join("directory.wav");
        std::fs::write(&recording, [])?;
        std::fs::write(&text, [])?;
        std::fs::create_dir(&fake_file)?;

        validate_relinked_media(&recording)?;
        for path in [
            text.as_path(),
            fake_file.as_path(),
            &directory.path().join("missing.mp4"),
            Path::new("relative.mp4"),
            Path::new("https://example.test/recording.mp4"),
        ] {
            assert!(validate_relinked_media(path).is_err());
        }
        #[cfg(windows)]
        assert!(validate_relinked_media(Path::new(r"\\server\share\recording.mp4")).is_err());
        Ok(())
    }
}
