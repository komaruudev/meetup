use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Hysteresis threshold: suppress transient speaker flips shorter than 400 ms.
const HYSTERESIS_MS: i64 = 400;
/// Split dialogue blocks when a pause within the same speaker exceeds 1.8 s.
const PAUSE_SPLIT_MS: i64 = 1_800;

/// Single recognized word with millisecond timestamps and assigned 1-based speaker ID.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TimedWord {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker_id: i32,
}

/// Speaker diarization interval produced by Sortformer / Nemotron Diarization.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerInterval {
    pub speaker_id: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub confidence: f32,
}

/// Contiguous speaker dialogue turn displayed in the transcript pane and stored in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DialogueSegment {
    pub id: String,
    pub speaker_id: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub words: Vec<TimedWord>,
}

/// Align word timestamps to speaker diarization intervals via maximum temporal overlap / `IoU`,
/// smooth transient `< 400ms` speaker flips with hysteresis, and group into dialogue segments.
#[must_use]
pub fn align_words_to_speakers(
    words: &[TimedWord],
    intervals: &[SpeakerInterval],
    max_speakers_hint: Option<u32>,
) -> Vec<DialogueSegment> {
    if words.is_empty() {
        return Vec::new();
    }

    let max_spk = max_speakers_hint.and_then(|v| i32::try_from(v).ok());
    let mut assigned = Vec::with_capacity(words.len());

    for word in words {
        let mut w = word.clone();
        if !intervals.is_empty() {
            w.speaker_id = best_speaker_for_word(word, intervals, max_spk);
        } else if w.speaker_id <= 0 {
            w.speaker_id = 1;
        }
        assigned.push(w);
    }

    apply_hysteresis_smoothing(&mut assigned, HYSTERESIS_MS);
    group_into_dialogue_segments(&assigned)
}

/// Choose the speaker with maximum temporal overlap (tie-broken by `IoU`, then confidence).
/// Falls back to the nearest interval within 1.5 s if the word falls in a slight boundary gap.
fn best_speaker_for_word(
    word: &TimedWord,
    intervals: &[SpeakerInterval],
    max_speakers: Option<i32>,
) -> i32 {
    let w_start = word.start_ms;
    let w_end = word.end_ms.max(word.start_ms + 1);
    let w_len = w_end - w_start;

    let mut best_speaker = if word.speaker_id > 0 {
        word.speaker_id
    } else {
        1
    };
    let mut best_overlap = 0_i64;
    let mut best_iou = 0.0_f64;

    for iv in intervals {
        let spk = clamp_speaker_id(iv.speaker_id, max_speakers);
        let iv_start = iv.start_ms;
        let iv_end = iv.end_ms.max(iv.start_ms + 1);

        let ov_start = w_start.max(iv_start);
        let ov_end = w_end.min(iv_end);
        let overlap = (ov_end - ov_start).max(0);

        if overlap > 0 {
            let union = (w_len + (iv_end - iv_start) - overlap).max(1);
            #[allow(clippy::cast_precision_loss)]
            let iou = overlap as f64 / union as f64;
            if overlap > best_overlap || (overlap == best_overlap && iou > best_iou) {
                best_overlap = overlap;
                best_iou = iou;
                best_speaker = spk;
            }
        }
    }

    if best_overlap > 0 {
        return best_speaker;
    }

    // Nearest-interval fallback when diarizer boundaries lag/lead by a few hundred ms.
    let w_mid = (w_start + w_end) / 2;
    let mut nearest_dist = i64::MAX;
    for iv in intervals {
        let dist = if w_mid < iv.start_ms {
            iv.start_ms - w_mid
        } else if w_mid > iv.end_ms {
            w_mid - iv.end_ms
        } else {
            0
        };
        if dist < nearest_dist && dist <= 1_500 {
            nearest_dist = dist;
            best_speaker = clamp_speaker_id(iv.speaker_id, max_speakers);
        }
    }

    best_speaker
}

fn clamp_speaker_id(raw_id: i32, max_speakers: Option<i32>) -> i32 {
    let base = if raw_id <= 0 { 1 } else { raw_id };
    if let Some(limit) = max_speakers {
        if limit >= 1 && base > limit {
            return ((base - 1) % limit) + 1;
        }
    }
    base
}

/// Suppress short speaker runs (`< threshold_ms`) surrounded by the same speaker on both sides,
/// preventing visual chatter from brief overlapping filler sounds.
fn apply_hysteresis_smoothing(words: &mut [TimedWord], threshold_ms: i64) {
    if words.len() < 3 {
        return;
    }

    // Identify contiguous speaker runs as (start_idx, end_idx_exclusive, speaker_id).
    let mut runs: Vec<(usize, usize, i32)> = Vec::new();
    let mut run_start = 0_usize;
    for i in 1..words.len() {
        if words[i].speaker_id != words[run_start].speaker_id {
            runs.push((run_start, i, words[run_start].speaker_id));
            run_start = i;
        }
    }
    runs.push((run_start, words.len(), words[run_start].speaker_id));

    if runs.len() < 3 {
        return;
    }

    for r in 1..(runs.len() - 1) {
        let (s_idx, e_idx, _) = runs[r];
        let prev_spk = runs[r - 1].2;
        let next_spk = runs[r + 1].2;

        if prev_spk == next_spk {
            let duration = words[e_idx - 1].end_ms - words[s_idx].start_ms;
            if duration < threshold_ms {
                for word in &mut words[s_idx..e_idx] {
                    word.speaker_id = prev_spk;
                }
                runs[r].2 = prev_spk;
            }
        }
    }
}

/// Merge contiguous words of the same speaker into readable dialogue blocks.
#[must_use]
pub fn group_into_dialogue_segments(words: &[TimedWord]) -> Vec<DialogueSegment> {
    if words.is_empty() {
        return Vec::new();
    }

    let mut segments = Vec::new();
    let mut current_words: Vec<TimedWord> = Vec::with_capacity(24);

    for word in words {
        let should_split = current_words.last().is_some_and(|prev| {
            prev.speaker_id != word.speaker_id || (word.start_ms - prev.end_ms) > PAUSE_SPLIT_MS
        });

        if should_split && !current_words.is_empty() {
            segments.push(build_segment(&current_words));
            current_words.clear();
        }
        current_words.push(word.clone());
    }

    if !current_words.is_empty() {
        segments.push(build_segment(&current_words));
    }

    segments
}

fn build_segment(words: &[TimedWord]) -> DialogueSegment {
    let first = &words[0];
    let last = &words[words.len() - 1];
    let text = join_words(words);
    DialogueSegment {
        id: Uuid::new_v4().to_string(),
        speaker_id: first.speaker_id,
        start_ms: first.start_ms,
        end_ms: last.end_ms,
        text,
        words: words.to_vec(),
    }
}

/// Join word tokens into natural Russian/English prose without inserting spaces before punctuation.
#[must_use]
pub fn join_words(words: &[TimedWord]) -> String {
    let estimated_len: usize = words.iter().map(|w| w.text.len() + 1).sum();
    let mut out = String::with_capacity(estimated_len);

    for word in words {
        let trimmed = word.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let starts_with_closing_punct = trimmed
            .chars()
            .next()
            .is_some_and(|c| matches!(c, '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '»'));

        if !out.is_empty() && !starts_with_closing_punct {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start_ms: i64, end_ms: i64) -> TimedWord {
        TimedWord {
            text: text.to_string(),
            start_ms,
            end_ms,
            speaker_id: 0,
        }
    }

    #[test]
    fn aligns_words_by_iou_and_smooths_short_hysteresis_blip() {
        let words = vec![
            word("Привет,", 0, 500),
            word("давайте", 500, 900),
            word("ну", 950, 1200), // 250ms blip attributed to speaker 2
            word("начнём", 1250, 1700),
            word("доклад.", 1700, 2200),
            word("Спасибо,", 2400, 2900),
            word("поехали.", 2900, 3500),
        ];

        let intervals = vec![
            SpeakerInterval {
                speaker_id: 1,
                start_ms: 0,
                end_ms: 940,
                confidence: 0.95,
            },
            SpeakerInterval {
                speaker_id: 2,
                start_ms: 940,
                end_ms: 1220,
                confidence: 0.60,
            },
            SpeakerInterval {
                speaker_id: 1,
                start_ms: 1220,
                end_ms: 2300,
                confidence: 0.96,
            },
            SpeakerInterval {
                speaker_id: 2,
                start_ms: 2350,
                end_ms: 3600,
                confidence: 0.94,
            },
        ];

        let segments = align_words_to_speakers(&words, &intervals, None);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].speaker_id, 1);
        assert_eq!(segments[0].text, "Привет, давайте ну начнём доклад.");
        assert_eq!(segments[1].speaker_id, 2);
        assert_eq!(segments[1].text, "Спасибо, поехали.");
    }
}
