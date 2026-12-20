use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diarization::DialogueSegment;
use crate::error::{AppResult, MeetupError};
use crate::storage::{ProjectDetail, SpeakerMeta, TranscriptPass};
use crate::vocabulary::VocabEntry;

/// Time window width (30 seconds) for aligning multi-pass hypotheses cleanly for LLM cross-referencing.
const MULTIPASS_WINDOW_MS: i64 = 30_000;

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

impl ExportFormat {
    #[must_use]
    pub const fn supports_speaker_filter(self) -> bool {
        matches!(self, Self::Txt | Self::Srt | Self::Vtt)
    }
}

/// Supported AI summary export formats.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SummaryExportFormat {
    Md,
    Txt,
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

/// Export dialogue or subtitles for one speaker, preserving the original timecodes.
///
/// # Errors
/// Returns an error if the format does not support filtering or no saved dialogue matches.
pub fn export_speaker_transcript(
    mut detail: ProjectDetail,
    speaker_id: i32,
    format: ExportFormat,
) -> AppResult<String> {
    if !format.supports_speaker_filter() {
        return Err(MeetupError::InvalidInput(
            "формат не поддерживает экспорт реплик одного спикера".to_string(),
        ));
    }
    detail
        .segments
        .retain(|segment| segment.speaker_id == speaker_id);
    if detail.segments.is_empty() {
        return Err(MeetupError::InvalidInput(
            "у выбранного спикера нет сохранённых реплик".to_string(),
        ));
    }
    export_project(&detail, format)
}

/// Sanitize a meetup title into a safe cross-platform file stem for `<meetup_name>.multipass.md`.
#[must_use]
pub fn sanitize_file_stem(title: &str) -> String {
    let mut cleaned = String::with_capacity(title.len());
    for ch in title.trim().chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim_matches(['.', ' ', '_']);
    if trimmed.is_empty() {
        "meetup".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Deterministic project-storage path `<bundles_dir>/<project_id>/<meetup_name>.multipass.md`.
#[must_use]
pub fn multipass_bundle_path(bundles_dir: &Path, project_id: &str, title: &str) -> PathBuf {
    let safe_name = sanitize_file_stem(title);
    bundles_dir
        .join(project_id)
        .join(format!("{safe_name}.multipass.md"))
}

/// Render and persist the unified `<meetup_name>.multipass.md` bundle in project storage.
///
/// # Errors
/// Returns an I/O error if the bundle directory or file cannot be written.
pub fn write_multipass_bundle(
    bundles_dir: &Path,
    detail: &ProjectDetail,
    passes: &[TranscriptPass],
    vocab: &[VocabEntry],
) -> AppResult<PathBuf> {
    let target = multipass_bundle_path(bundles_dir, &detail.summary.id, &detail.summary.title);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = render_multipass_bundle(detail, passes, vocab);
    std::fs::write(&target, content)?;
    Ok(target)
}

/// Build the unified single-file multi-pass bundle (`<meetup_name>.multipass.md`) combining:
/// 1. Active Custom Vocabulary canonical terms & spoken aliases.
/// 2. Pass metadata summary (`прогон 1`, `прогон 2`, ...).
/// 3. Speaker-attributed, timestamped transcripts from Pass 1 and all additional passes,
///    aligned cleanly by 30-second time windows so an LLM can cross-reference noisy words.
#[must_use]
pub fn render_multipass_bundle(
    detail: &ProjectDetail,
    passes: &[TranscriptPass],
    vocab: &[VocabEntry],
) -> String {
    let total_passes = 1 + passes.len();
    let mut out =
        String::with_capacity(detail.segments.len() * 110 * total_passes + vocab.len() * 48 + 512);

    out.extend([
        "# ",
        &detail.summary.title,
        " — мультипроходная расшифровка\n\n- длительность: `",
        &format_short_time(detail.summary.duration_ms),
        "`\n- всего прогонов: ",
        &total_passes.to_string(),
        "\n",
    ]);
    if let Some(model) = &detail.summary.model_name {
        out.extend(["- модель распознавания: `", model, "`\n"]);
    }
    out.push('\n');

    out.push_str("## Словарь терминов (Custom Vocabulary)\n\n");
    if vocab.is_empty() {
        out.push_str("- активный словарь не подключён\n\n");
    } else {
        for entry in vocab {
            let canonical = entry.canonical.trim();
            if canonical.is_empty() {
                continue;
            }
            out.extend(["- **", canonical, "**"]);
            if !entry.aliases.is_empty() {
                out.push_str(" — варианты: ");
                for (idx, alias) in entry.aliases.iter().enumerate() {
                    if idx != 0 {
                        out.push_str(", ");
                    }
                    out.push_str(alias);
                }
            }
            out.push('\n');
        }
        out.push('\n');
    }

    out.push_str("## Прогоны распознавания\n\n");
    let primary_device = detail
        .summary
        .device_label
        .as_deref()
        .unwrap_or("локальное устройство");
    out.extend([
        "- **прогон 1 (основной)** — ",
        primary_device,
        " (сегментов: ",
        &detail.segments.len().to_string(),
        ")\n",
    ]);
    for pass in passes {
        out.extend([
            "- **прогон ",
            &pass.pass_number.to_string(),
            "** — ",
            &pass.label,
            " (`",
            &pass.params_summary,
            "`; сегментов: ",
            &pass.segments.len().to_string(),
            ")\n",
        ]);
    }
    out.push('\n');

    out.push_str("## Выровненные по времени расшифровки\n\n");
    out.push_str(&render_aligned_multipass_sections(
        &detail.segments,
        passes,
        &detail.speakers,
    ));

    out
}

/// Align Pass 1 (primary) and additional passes (`прогон 2`, `прогон 3`, ...) by 30-second
/// time windows so an LLM or human can directly compare hypotheses around noisy words.
#[must_use]
pub fn render_aligned_multipass_sections(
    primary: &[DialogueSegment],
    passes: &[TranscriptPass],
    speakers: &[SpeakerMeta],
) -> String {
    let mut speaker_names = HashMap::with_capacity(speakers.len());
    for spk in speakers {
        speaker_names.insert(spk.speaker_id, spk.display_name.as_str());
    }

    // Sparse recording timestamps must not allocate one bucket per elapsed window.
    let mut windows: BTreeMap<i64, HashMap<usize, Vec<&DialogueSegment>>> = BTreeMap::new();
    for (pass_idx, segments) in std::iter::once(primary)
        .chain(passes.iter().map(|pass| pass.segments.as_slice()))
        .enumerate()
    {
        for seg in segments {
            let start = seg.start_ms.max(0);
            let end = seg.end_ms.max(start);
            let midpoint = start + (end - start) / 2;
            let window = midpoint - midpoint % MULTIPASS_WINDOW_MS;
            windows
                .entry(window)
                .or_default()
                .entry(pass_idx)
                .or_default()
                .push(seg);
        }
    }
    if windows.is_empty() {
        return "_сегменты расшифровки отсутствуют_\n".to_string();
    }

    let mut out = String::new();
    for (start, groups) in windows {
        out.extend([
            "### окно `",
            &format_short_time(start),
            " – ",
            &format_short_time(start.saturating_add(MULTIPASS_WINDOW_MS)),
            "`\n\n",
        ]);
        out.push_str("**прогон 1 (основной)**\n");
        append_window_segments(&mut out, groups.get(&0).map(Vec::as_slice), &speaker_names);
        for (index, pass) in passes.iter().enumerate() {
            out.extend([
                "**прогон ",
                &pass.pass_number.to_string(),
                " (",
                &pass.label,
                ")**\n",
            ]);
            append_window_segments(
                &mut out,
                groups.get(&(index + 1)).map(Vec::as_slice),
                &speaker_names,
            );
        }
    }
    out
}

fn append_window_segments(
    out: &mut String,
    segments: Option<&[&DialogueSegment]>,
    speakers: &HashMap<i32, &str>,
) {
    if let Some(segments) = segments {
        for seg in segments {
            let label = speaker_label(seg.speaker_id, speakers);
            out.extend([
                "- `",
                &format_short_time(seg.start_ms),
                "` **",
                label.as_ref(),
                "**: ",
                &seg.text,
                "\n",
            ]);
        }
    } else {
        out.push_str("- _тишина / не распознано_\n");
    }
    out.push('\n');
}

/// Format an AI-generated summary for disk export (`.md` or `.txt`).
#[must_use]
pub fn export_summary_text(title: &str, content_md: &str, format: SummaryExportFormat) -> String {
    match format {
        SummaryExportFormat::Md => {
            let trimmed = content_md.trim();
            if trimmed.starts_with('#') && !trimmed.starts_with("##") {
                format!("{trimmed}\n")
            } else {
                format!("# {title} — резюме встречи\n\n{trimmed}\n")
            }
        }
        SummaryExportFormat::Txt => {
            let mut out = String::with_capacity(content_md.len() + title.len() + 32);
            out.extend([title, " — резюме встречи\n\n"]);
            let mut fence_width = None;
            for raw_line in content_md.lines() {
                let marker = raw_line.trim_start();
                let backticks = marker.bytes().take_while(|byte| *byte == b'`').count();
                if let Some(width) = fence_width {
                    if backticks >= width && marker.trim_start_matches('`').trim().is_empty() {
                        fence_width = None;
                    } else {
                        out.extend([raw_line, "\n"]);
                    }
                    continue;
                }
                if backticks >= 3 {
                    fence_width = Some(backticks);
                    continue;
                }
                let line = raw_line.trim_end();
                if let Some(heading) = line.strip_prefix("### ") {
                    out.push_str(&strip_inline_md(heading));
                    out.push(':');
                } else if let Some(heading) = line.strip_prefix("## ") {
                    out.push('\n');
                    out.push_str(&strip_inline_md(heading).to_uppercase());
                } else if let Some(heading) = line.strip_prefix("# ") {
                    out.push_str(&strip_inline_md(heading));
                } else {
                    out.push_str(&strip_inline_md(line));
                }
                out.push('\n');
            }
            out
        }
    }
}

fn strip_inline_md(line: &str) -> String {
    line.replace("**", "").replace('`', "")
}

fn speaker_label<'a>(speaker_id: i32, map: &'a HashMap<i32, &'a str>) -> std::borrow::Cow<'a, str> {
    if let Some(&name) = map.get(&speaker_id) {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(format!("спикер {speaker_id}"))
    }
}

fn write_caption_fragment(out: &mut String, text: &str, webvtt: bool) {
    if !webvtt {
        out.push_str(text);
        return;
    }
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
}

fn write_caption_label(out: &mut String, label: &str, webvtt: bool) {
    for (index, word) in label.split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        write_caption_fragment(out, word, webvtt);
    }
}

fn write_caption_lines(out: &mut String, text: &str, webvtt: bool) {
    // A blank line is a cue separator, not part of an SRT or WebVTT cue.
    for (index, line) in text
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        if index > 0 {
            out.push('\n');
        }
        write_caption_fragment(out, line, webvtt);
    }
}

fn render_srt(segments: &[DialogueSegment], speakers: &HashMap<i32, &str>) -> String {
    let mut out = String::with_capacity(segments.len() * 96);
    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let label = speaker_label(seg.speaker_id, speakers);
        out.extend([
            (idx + 1).to_string().as_str(),
            "\n",
            &format_timestamp(seg.start_ms, ','),
            " --> ",
            &format_timestamp(seg.end_ms, ','),
            "\n[",
        ]);
        write_caption_label(&mut out, &label, false);
        out.push_str("] ");
        write_caption_lines(&mut out, &seg.text, false);
        out.push('\n');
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
        out.extend([
            format_timestamp(seg.start_ms, '.').as_str(),
            " --> ",
            &format_timestamp(seg.end_ms, '.'),
            "\n<v ",
        ]);
        write_caption_label(&mut out, &label, true);
        out.push('>');
        write_caption_lines(&mut out, &seg.text, true);
        out.push_str("</v>\n");
    }
    out
}

fn render_txt(segments: &[DialogueSegment], speakers: &HashMap<i32, &str>) -> String {
    let mut out = String::with_capacity(segments.len() * 80);
    for seg in segments {
        let label = speaker_label(seg.speaker_id, speakers);
        out.extend([
            "[",
            &format_short_time(seg.start_ms),
            "] ",
            label.as_ref(),
            ": ",
            &seg.text,
            "\n",
        ]);
    }
    out
}

fn render_markdown(
    title: &str,
    segments: &[DialogueSegment],
    speakers: &HashMap<i32, &str>,
) -> String {
    let mut out = String::with_capacity(segments.len() * 96 + title.len() + 32);
    out.extend(["# ", title, "\n\n"]);
    for seg in segments {
        let label = speaker_label(seg.speaker_id, speakers);
        out.extend([
            "**",
            label.as_ref(),
            "** `",
            &format_short_time(seg.start_ms),
            "`  \n",
            &seg.text,
            "\n\n",
        ]);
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
                extra_pass_count: 0,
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
                start_ms: 1_250,
                end_ms: 4_800,
                text: "Привет, используем Rust и Kubernetes.".to_string(),
                words: vec![],
            }],
            passes: vec![],
            ai_summary: None,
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

    #[test]
    fn plain_text_summary_keeps_fenced_code_unchanged() {
        let markdown = "## решение\r\n\r\n````sh\r\n## preserve lower\r\nprintf '%s' '`a` ** b'\r\n  indented  \r\n```\r\n````\r\n\r\n## итог";
        let txt = export_summary_text("test", markdown, SummaryExportFormat::Txt);
        assert!(txt.contains("\nРЕШЕНИЕ\n"));
        assert!(txt.contains("## preserve lower\nprintf '%s' '`a` ** b'\n  indented  \n```\n"));
        assert!(txt.ends_with("ИТОГ\n"));
        assert!(!txt.contains("````"));
        assert!(
            export_summary_text("test", "```\n## literal `code`", SummaryExportFormat::Txt)
                .ends_with("## literal `code`\n")
        );
        assert!(export_summary_text("test", markdown, SummaryExportFormat::Md).contains("````sh"));
    }

    #[test]
    fn multiline_subtitles_keep_caption_boundaries_and_literal_webvtt_text(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut detail = sample_detail();
        detail
            .speakers
            .first_mut()
            .ok_or("missing fixture speaker")?
            .display_name = "Аня\r\n & <коллега>".to_string();
        detail
            .segments
            .first_mut()
            .ok_or("missing fixture segment")?
            .text = "first <line>\r\n\r\nsecond & line\n \nthird".to_string();
        detail.segments.push(DialogueSegment {
            id: "s2".to_string(),
            speaker_id: 1,
            start_ms: 5000,
            end_ms: 6000,
            text: "following cue".to_string(),
            words: Vec::new(),
        });

        let vtt = export_project(&detail, ExportFormat::Vtt)?;
        assert!(vtt.contains(
            "<v Аня &amp; &lt;коллега&gt;>first &lt;line&gt;\nsecond &amp; line\nthird</v>"
        ));
        assert!(vtt.contains("\n\n00:00:05.000 --> 00:00:06.000\n"));
        assert!(vtt.ends_with("following cue</v>\n"));
        let srt = export_project(&detail, ExportFormat::Srt)?;
        assert!(srt.contains("[Аня & <коллега>] first <line>\nsecond & line\nthird\n\n2\n"));
        let txt = export_project(&detail, ExportFormat::Txt)?;
        assert!(txt.contains("first <line>\r\n\r\nsecond & line"));
        Ok(())
    }

    #[test]
    fn speaker_exports_keep_the_selected_id_and_original_timestamps(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut detail = sample_detail();
        detail
            .speakers
            .first_mut()
            .ok_or("missing fixture speaker")?
            .display_name = "Participant".to_string();
        detail.speakers.push(SpeakerMeta {
            speaker_id: 2,
            display_name: "Participant".to_string(),
            color_index: 1,
        });
        detail.segments.push(DialogueSegment {
            id: "s2".to_string(),
            speaker_id: 2,
            start_ms: 5_000,
            end_ms: 6_000,
            text: "not the same speaker".to_string(),
            words: vec![],
        });
        detail.segments.push(DialogueSegment {
            id: "s3".to_string(),
            speaker_id: 1,
            start_ms: 7_000,
            end_ms: 8_000,
            text: "Rust\nClickHouse".to_string(),
            words: vec![],
        });

        let complete = export_project(&detail, ExportFormat::Txt)?;
        assert!(complete.contains("not the same speaker"));
        let filtered = export_speaker_transcript(detail.clone(), 1, ExportFormat::Txt)?;
        assert!(filtered.starts_with("[00:01] Participant: "));
        assert!(filtered.ends_with("[00:07] Participant: Rust\nClickHouse\n"));
        assert!(!filtered.contains("not the same speaker"));
        let srt = export_speaker_transcript(detail.clone(), 1, ExportFormat::Srt)?;
        assert!(srt.starts_with("1\n00:00:01,250 --> 00:00:04,800\n"));
        assert!(srt.contains("\n2\n00:00:07,000 --> 00:00:08,000\n"));
        assert!(!srt.contains("not the same speaker"));
        let vtt = export_speaker_transcript(detail, 1, ExportFormat::Vtt)?;
        assert!(vtt.starts_with("WEBVTT"));
        assert_eq!(vtt.matches("WEBVTT").count(), 1);
        assert!(vtt.contains("00:00:01.250 --> 00:00:04.800"));
        assert!(vtt.contains("00:00:07.000 --> 00:00:08.000"));
        assert!(!vtt.contains("not the same speaker"));
        for format in [ExportFormat::Md, ExportFormat::Json] {
            assert!(matches!(
                export_speaker_transcript(sample_detail(), 1, format),
                Err(MeetupError::InvalidInput(_))
            ));
        }
        assert!(matches!(
            export_speaker_transcript(sample_detail(), 2, ExportFormat::Srt),
            Err(MeetupError::InvalidInput(_))
        ));
        Ok(())
    }

    #[test]
    fn aligned_export_does_not_allocate_empty_windows_for_sparse_timestamps(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut detail = sample_detail();
        let seg = detail.segments.first_mut().ok_or("missing transcript")?;
        seg.start_ms = i64::MAX - 1;
        seg.end_ms = i64::MAX;
        let output = render_aligned_multipass_sections(&detail.segments, &[], &detail.speakers);
        assert_eq!(output.matches("### ").count(), 1);
        assert!(output.contains("Kubernetes"));
        Ok(())
    }

    #[test]
    fn multipass_bundle_combines_vocab_and_window_aligned_passes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let detail = sample_detail();
        let passes = vec![TranscriptPass {
            id: "p2".to_string(),
            project_id: "p1".to_string(),
            pass_number: 2,
            label: "beam + усиленный словарь".to_string(),
            params_summary: "BeamSearch, vocab=0.90".to_string(),
            segments: vec![DialogueSegment {
                id: "s2".to_string(),
                speaker_id: 1,
                start_ms: 1_300,
                end_ms: 4_900,
                text: "Привет, используем Rust и Kubernetes в продакшене.".to_string(),
                words: vec![],
            }],
            created_at: 0,
        }];
        let vocab = vec![VocabEntry {
            canonical: "Kubernetes".to_string(),
            aliases: vec!["кубернетес".to_string(), "кубер".to_string()],
        }];

        let dir = tempfile::tempdir()?;
        let path = write_multipass_bundle(dir.path(), &detail, &passes, &vocab)?;
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("Rust Meetup.multipass.md")
        );
        let content = std::fs::read_to_string(&path)?;
        assert!(content.contains("## Словарь терминов"));
        assert!(content.contains("**Kubernetes** — варианты: кубернетес, кубер"));
        assert!(content.contains("окно `00:00 – 00:30`"));
        assert!(content.contains("**прогон 1 (основной)**"));
        assert!(content.contains("**прогон 2 (beam + усиленный словарь)**"));
        assert!(content.contains("**Егор**: Привет, используем Rust и Kubernetes в продакшене."));

        let txt = export_summary_text(
            "Rust Meetup",
            "## краткое резюме\nОбсудили **Rust** и `Kubernetes`.",
            SummaryExportFormat::Txt,
        );
        assert!(txt.contains("КРАТКОЕ РЕЗЮМЕ"));
        assert!(txt.contains("Обсудили Rust и Kubernetes."));
        Ok(())
    }
}
