use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::RANGE;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::error::{AppResult, MeetupError};
use crate::models::CatalogModel;

/// Streaming progress updates for model downloads over Tauri IPC.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DownloadEvent {
    Started {
        model_id: String,
        total_bytes: u64,
    },
    Progress {
        model_id: String,
        downloaded_bytes: u64,
        total_bytes: u64,
        speed_bytes_per_sec: u64,
    },
    Verifying {
        model_id: String,
    },
    Completed {
        model_id: String,
        path: String,
    },
    Cancelled {
        model_id: String,
    },
    Failed {
        model_id: String,
        message: String,
    },
}

/// Download a GGUF model into `dest_dir` with HTTP Range resume, SHA-256 verification, and cancellation.
///
/// # Errors
/// Returns [`MeetupError::Download`] or [`MeetupError::Cancelled`] on failure or user cancellation.
pub async fn download_catalog_model<F>(
    catalog: &CatalogModel,
    dest_dir: impl AsRef<Path>,
    cancel: CancellationToken,
    mut on_event: F,
) -> AppResult<PathBuf>
where
    F: FnMut(DownloadEvent),
{
    let dest_dir = dest_dir.as_ref();
    tokio::fs::create_dir_all(dest_dir).await?;

    let final_path = dest_dir.join(&catalog.file_name);
    let part_path = dest_dir.join(format!("{}.part", catalog.file_name));

    let existing_bytes = tokio::fs::metadata(&part_path).await.map_or(0, |m| m.len());

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("meetup-desktop/0.1")
        .build()
        .map_err(|e| MeetupError::Download(e.to_string()))?;

    let mut request = client.get(&catalog.url);
    if existing_bytes > 0 {
        request = request.header(RANGE, format!("bytes={existing_bytes}-"));
    }

    let response = request
        .send()
        .await
        .map_err(|e| MeetupError::Download(format!("не удалось подключиться к серверу: {e}")))?;

    let status = response.status();
    let (resuming, mut downloaded_bytes) = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        (true, existing_bytes)
    } else if status.is_success() {
        (false, 0)
    } else if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
        && existing_bytes >= catalog.size_bytes
    {
        // Already downloaded completely in .part; skip straight to SHA-256 verification.
        return verify_and_commit(catalog, &part_path, &final_path, &mut on_event).await;
    } else {
        return Err(MeetupError::Download(format!(
            "сервер вернул статус {status}"
        )));
    };

    let total_bytes = response
        .content_length()
        .map_or(catalog.size_bytes, |cl| downloaded_bytes + cl);

    on_event(DownloadEvent::Started {
        model_id: catalog.id.clone(),
        total_bytes,
    });

    let mut file = if resuming {
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(&part_path)
            .await?
    } else {
        tokio::fs::File::create(&part_path).await?
    };

    let mut stream = response.bytes_stream();
    let started_at = Instant::now();
    let initial_bytes = downloaded_bytes;
    let mut last_emit = Instant::now();

    while let Some(chunk_res) = stream.next().await {
        if cancel.is_cancelled() {
            file.flush().await?;
            on_event(DownloadEvent::Cancelled {
                model_id: catalog.id.clone(),
            });
            return Err(MeetupError::Cancelled);
        }

        let chunk = chunk_res.map_err(|e| MeetupError::Download(e.to_string()))?;
        file.write_all(&chunk).await?;
        downloaded_bytes = downloaded_bytes.saturating_add(chunk.len() as u64);

        if last_emit.elapsed() >= Duration::from_millis(120) || downloaded_bytes >= total_bytes {
            let elapsed_ms = started_at.elapsed().as_millis().max(1);
            let delta = u128::from(downloaded_bytes.saturating_sub(initial_bytes));
            let speed = u64::try_from((delta * 1000) / elapsed_ms).unwrap_or(0);
            on_event(DownloadEvent::Progress {
                model_id: catalog.id.clone(),
                downloaded_bytes,
                total_bytes,
                speed_bytes_per_sec: speed,
            });
            last_emit = Instant::now();
        }
    }

    file.flush().await?;
    drop(file);

    if cancel.is_cancelled() {
        on_event(DownloadEvent::Cancelled {
            model_id: catalog.id.clone(),
        });
        return Err(MeetupError::Cancelled);
    }

    verify_and_commit(catalog, &part_path, &final_path, &mut on_event).await
}

async fn verify_and_commit<F>(
    catalog: &CatalogModel,
    part_path: &Path,
    final_path: &Path,
    on_event: &mut F,
) -> AppResult<PathBuf>
where
    F: FnMut(DownloadEvent),
{
    on_event(DownloadEvent::Verifying {
        model_id: catalog.id.clone(),
    });

    if !catalog.sha256.is_empty() {
        let part_owned = part_path.to_path_buf();
        let actual = tokio::task::spawn_blocking(move || compute_sha256_hex(&part_owned))
            .await
            .map_err(|e| MeetupError::Download(format!("ошибка проверки хеша: {e}")))??;

        if !actual.eq_ignore_ascii_case(&catalog.sha256) {
            let _ = tokio::fs::remove_file(part_path).await;
            return Err(MeetupError::Download(
                "контрольная сумма SHA-256 не совпала, файл удалён — попробуйте скачать снова"
                    .to_string(),
            ));
        }
    }

    if tokio::fs::try_exists(final_path).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(final_path).await;
    }
    tokio::fs::rename(part_path, final_path).await?;

    on_event(DownloadEvent::Completed {
        model_id: catalog.id.clone(),
        path: final_path.to_string_lossy().into_owned(),
    });

    Ok(final_path.to_path_buf())
}

/// Compute lowercase hex SHA-256 digest of a file using buffered streaming I/O.
///
/// # Errors
/// Returns an I/O error if the file cannot be read.
pub fn compute_sha256_hex(path: impl AsRef<Path>) -> AppResult<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024].into_boxed_slice();

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}
