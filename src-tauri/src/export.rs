use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::diarization::DialogueSegment;
use crate::error::AppResult;
use crate::storage::ProjectDetail;

/// Supported transcript export formats.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Srt,
    Vtt,
    Txt,
    Md,
    Json,
}

/// Export a meetup project's transcript preserving natural capitalization and custom speaker names.
///
/// # Errors
/// Returns an error if JSON serialization fails.
pub fn export_project(detail: &ProjectDetail, format: ExportFormat) -> AppResult<String> {
    let mut speaker_names = HashMap::with_capacity(detail.speakers.len());
    for spk in &detail.speakers {
        speaker_names.insert(spk.speaker_id, spk.display_name.as_str());
    }

    match format {
        ExportFormat::Srt => Ok(render_srt(&detail.segments, &speaker_names)),
        ExportFormat::Vtt => Ok(render_vtt(&detail.segments, &speaker_names)),
        ExportFormat::Txt => Ok(render_txt(&detail.segments, &speaker_names)),
        ExportFormat::Md => Ok(render_markdown(
            &detail.summary.title,
            &detail.segments,
            &speaker_names,
        )),
        ExportFormat::Json => Ok(serde_json::to_string_pretty(detail)?),
    }
}

fn speaker_label<'a>(speaker_id: i32, map: &'a HashMap<i32, &'a str>) -> std::borrow::Cow<'a, str> {
    if let Some(&name) = map.get(&speaker_id) {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(format!("спикер {speaker_id}"))
    }
}

fn render_srt(segments: &[DialogueSegment], speakers: &HashMap<i32, &str>) -> String {
    let mut out = String::with_capacity(segments.len() * 96);
    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let label = speaker_label(seg.speaker_id, speakers);
        let _ = writeln!(
            out,
            "{}\n{} --> {}\n[{}] {}",
            idx + 1,
            format_timestamp(seg.start_ms, ','),
            format_timestamp(seg.end_ms, ','),
            label,
            seg.text
        );
    }
    out
}

fn render_vtt(segments: &[DialogueSegment], speakers: &HashMap<i32, &str>) -> String {
    let mut out = String::with_capacity(segments.len() * 96 + 16);
    out.push_str("WEBVTT\n\n");
    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let label = speaker_label(seg.speaker_id, speakers);
        let _ = writeln!(
            out,
            "{} --> {}\n<v {}>{}</v>",
            format_timestamp(seg.start_ms, '.'),
            format_timestamp(seg.end_ms, '.'),
            label,
            seg.text
        );
    }
    out
}

fn render_txt(segments: &[DialogueSegment], speakers: &HashMap<i32, &str>) -> String {
    let mut out = String::with_capacity(segments.len() * 80);
    for seg in segments {
        let label = speaker_label(seg.speaker_id, speakers);
        let _ = writeln!(
            out,
            "[{}] {}: {}",
            format_short_time(seg.start_ms),
            label,
            seg.text
        );
    }
    out
}

fn render_markdown(
    title: &str,
    segments: &[DialogueSegment],
    speakers: &HashMap<i32, &str>,
) -> String {
    let mut out = String::with_capacity(segments.len() * 96 + title.len() + 32);
    let _ = writeln!(out, "# {title}\n");
    for seg in segments {
        let label = speaker_label(seg.speaker_id, speakers);
        let _ = writeln!(
            out,
            "**{}** `{}`  \n{}\n",
            label,
            format_short_time(seg.start_ms),
            seg.text
        );
    }
    out
}

fn format_timestamp(ms: i64, millis_sep: char) -> String {
    let clamped = ms.max(0);
    let hours = clamped / 3_600_000;
    let minutes = (clamped % 3_600_000) / 60_000;
    let seconds = (clamped % 60_000) / 1_000;
    let millis = clamped % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}{millis_sep}{millis:03}")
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
    use crate::storage::{ProjectSummary, SpeakerMeta};

    fn sample_detail() -> ProjectDetail {
        ProjectDetail {
            summary: ProjectSummary {
                id: "p1".to_string(),
                title: "Rust Meetup".to_string(),
                media_path: "video.mp4".to_string(),
                duration_ms: 10_000,
                language: Some("ru".to_string()),
                model_name: None,
                device_label: None,
                segment_count: 1,
                speaker_count: 1,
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
                start_ms: 1_250,
                end_ms: 4_800,
                text: "Привет, используем Rust и Kubernetes.".to_string(),
                words: vec![],
            }],
        }
    }

    #[test]
    fn exports_srt_vtt_and_markdown_preserving_casing() -> Result<(), Box<dyn std::error::Error>> {
        let detail = sample_detail();

        let srt = export_project(&detail, ExportFormat::Srt)?;
        assert!(srt.contains("00:00:01,250 --> 00:00:04,800"));
        assert!(srt.contains("[Егор] Привет, используем Rust и Kubernetes."));

        let vtt = export_project(&detail, ExportFormat::Vtt)?;
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.250 --> 00:00:04.800"));

        let md = export_project(&detail, ExportFormat::Md)?;
        assert!(md.contains("# Rust Meetup"));
        assert!(md.contains("**Егор** `00:01`"));

        let json = export_project(&detail, ExportFormat::Json)?;
        assert!(json.contains("Kubernetes"));
        Ok(())
    }
}
