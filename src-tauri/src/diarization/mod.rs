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
    group_owned_words(assigned.into_iter())
}

/// Choose the speaker with maximum temporal overlap (tie-broken by `IoU`, then interval order).
/// Falls back to the nearest interval within 1.5 s if the word falls in a slight boundary gap.
fn best_speaker_for_word(
    word: &TimedWord,
    intervals: &[SpeakerInterval],
    max_speakers: Option<i32>,
) -> i32 {
    let w_start = word.start_ms;
    let w_end = word.end_ms.max(word.start_ms.saturating_add(1));

    let mut best_speaker = if word.speaker_id > 0 {
        word.speaker_id
    } else {
        1
    };
    let mut best_overlap = 0_u64;
    let mut best_union = u64::MAX;

    for iv in intervals {
        let spk = clamp_speaker_id(iv.speaker_id, max_speakers);
        let iv_start = iv.start_ms;
        let iv_end = iv.end_ms.max(iv.start_ms.saturating_add(1));

        let ov_start = w_start.max(iv_start);
        let ov_end = w_end.min(iv_end);
        if ov_end > ov_start {
            let overlap = ov_end.abs_diff(ov_start);
            // At equal overlap, a smaller union is exactly a higher IoU.
            let union = w_end.max(iv_end).abs_diff(w_start.min(iv_start));
            if overlap > best_overlap || (overlap == best_overlap && union < best_union) {
                best_overlap = overlap;
                best_union = union;
                best_speaker = spk;
            }
        }
    }

    if best_overlap > 0 {
        return best_speaker;
    }

    // Nearest-interval fallback when diarizer boundaries lag/lead by a few hundred ms.
    let w_mid = i128::from(w_start.midpoint(w_end));
    let mut nearest_dist = i128::MAX;
    for iv in intervals {
        let dist = if w_mid < i128::from(iv.start_ms) {
            i128::from(iv.start_ms) - w_mid
        } else if w_mid > i128::from(iv.end_ms) {
            w_mid - i128::from(iv.end_ms)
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

const fn clamp_speaker_id(raw_id: i32, max_speakers: Option<i32>) -> i32 {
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
    let mut runs = words
        .chunk_by_mut(|a, b| a.speaker_id == b.speaker_id)
        .peekable();
    let mut previous = None;
    while let Some(run) = runs.next() {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            continue;
        };
        let duration = last.end_ms.saturating_sub(first.start_ms);
        let right = runs
            .peek()
            .and_then(|next| next.first())
            .map(|word| word.speaker_id);
        let speaker = first.speaker_id;
        if let Some(neighbor) =
            previous.filter(|left| Some(*left) == right && duration < threshold_ms)
        {
            for word in run {
                word.speaker_id = neighbor;
            }
        } else {
            previous = Some(speaker);
        }
    }
}

/// Merge contiguous words of the same speaker into readable dialogue blocks.
#[must_use]
pub fn group_into_dialogue_segments(words: &[TimedWord]) -> Vec<DialogueSegment> {
    group_owned_words(words.iter().cloned())
}

fn group_owned_words(mut words: impl Iterator<Item = TimedWord>) -> Vec<DialogueSegment> {
    let mut segments = Vec::new();
    let mut next = words.next();
    while let Some(first) = next.take() {
        let speaker_id = first.speaker_id;
        let start_ms = first.start_ms;
        let mut end_ms = first.end_ms;
        let mut group = Vec::with_capacity(24);
        group.push(first);
        for word in words.by_ref() {
            if word.speaker_id != speaker_id
                || word.start_ms.saturating_sub(end_ms) > PAUSE_SPLIT_MS
            {
                next = Some(word);
                break;
            }
            end_ms = word.end_ms;
            group.push(word);
        }
        segments.push(DialogueSegment {
            id: Uuid::new_v4().to_string(),
            speaker_id,
            start_ms,
            end_ms,
            text: join_words(&group),
            words: group,
        });
    }
    segments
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
    fn aligns_words_by_iou_and_smooths_short_hysteresis_blip(
    ) -> Result<(), Box<dyn std::error::Error>> {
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
        let [first, second] = segments.as_slice() else {
            return Err("expected two dialogue segments".into());
        };
        assert_eq!(first.speaker_id, 1);
        assert_eq!(first.text, "Привет, давайте ну начнём доклад.");
        assert_eq!(second.speaker_id, 2);
        assert_eq!(second.text, "Спасибо, поехали.");
        Ok(())
    }
}
