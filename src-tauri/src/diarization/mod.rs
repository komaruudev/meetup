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
    SpeakerTimeline::new(intervals).align_owned(words.to_vec(), max_speakers_hint)
}

const NEAREST_MS: i64 = 1_500;

/// Borrowed once per ASR pass; interval order remains the tie breaker.
pub(crate) enum SpeakerTimeline<'a> {
    Ordered(&'a [SpeakerInterval]),
    Runs(Vec<&'a [SpeakerInterval]>),
    Full(&'a [SpeakerInterval]),
}

impl<'a> SpeakerTimeline<'a> {
    pub(crate) fn new(intervals: &'a [SpeakerInterval]) -> Self {
        // The native diarizer emits one ordered run per speaker. SQLite normally
        // supplies a single chronological run. Never reorder native ties.
        const MAX_RUNS: usize = 16;
        if intervals.iter().any(|iv| iv.end_ms < iv.start_ms) {
            return Self::Full(intervals);
        }
        let mut runs = intervals.chunk_by(|a, b| a.start_ms <= b.start_ms && a.end_ms <= b.end_ms);
        let (Some(first), Some(second)) = (runs.next(), runs.next()) else {
            return Self::Ordered(intervals);
        };
        let mut groups = vec![first, second];
        for run in runs {
            if groups.len() >= MAX_RUNS {
                // Arbitrarily shuffled input: the exact scan beats many tiny searches.
                return Self::Full(intervals);
            }
            groups.push(run);
        }
        Self::Runs(groups)
    }

    fn candidate_sets<'w>(
        &'w self,
        word: &'w TimedWord,
    ) -> impl Iterator<Item = &'a [SpeakerInterval]> + Clone + 'w {
        let (single, runs): (_, &[_]) = match self {
            Self::Ordered(intervals) => (Some(nearby(intervals, word)), &[]),
            Self::Runs(groups) => (None, groups.as_slice()),
            Self::Full(intervals) => (Some(*intervals), &[]),
        };
        single
            .into_iter()
            .chain(runs.iter().map(move |group| nearby(group, word)))
    }

    pub(crate) fn align_owned(
        &self,
        mut words: Vec<TimedWord>,
        max_speakers_hint: Option<u32>,
    ) -> Vec<DialogueSegment> {
        let max_spk = max_speakers_hint.and_then(|v| i32::try_from(v).ok());
        for word in &mut words {
            word.speaker_id =
                best_speaker_for_word(word, self.candidate_sets(word).flatten(), max_spk);
        }
        apply_hysteresis_smoothing(&mut words, HYSTERESIS_MS);
        group_owned_words(words.into_iter())
    }
}

fn nearby<'a>(intervals: &'a [SpeakerInterval], word: &TimedWord) -> &'a [SpeakerInterval] {
    let earliest = word.start_ms.saturating_sub(NEAREST_MS);
    let latest = word
        .end_ms
        .max(word.start_ms.saturating_add(1))
        .saturating_add(NEAREST_MS);
    let lo = intervals.partition_point(|iv| iv.end_ms < earliest);
    let hi = intervals.partition_point(|iv| iv.start_ms <= latest);
    // Keep both exact 1.5 s boundaries and original order for ties.
    intervals.get(lo..hi).unwrap_or(intervals)
}

/// Choose the speaker with maximum temporal overlap (tie-broken by `IoU`, then interval order).
/// Falls back to the nearest interval within 1.5 s if the word falls in a slight boundary gap.
fn best_speaker_for_word<'a>(
    word: &TimedWord,
    intervals: impl Iterator<Item = &'a SpeakerInterval> + Clone,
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

    // Only the iterator cursor is copied; interval data remains borrowed.
    for iv in intervals.clone() {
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
        if dist < nearest_dist && dist <= i128::from(NEAREST_MS) {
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

    fn interval(speaker_id: i32, start_ms: i64, end_ms: i64) -> SpeakerInterval {
        SpeakerInterval {
            speaker_id,
            start_ms,
            end_ms,
            confidence: 1.0,
        }
    }

    #[test]
    fn bounded_scorer_matches_full_scan_on_ties_gaps_overlap_and_extremes() {
        let cases = [
            vec![],
            vec![
                interval(4, i64::MIN, i64::MIN),
                interval(5, -2_000, -1_000),
                interval(3, -2_000, -1_000),
                interval(1, -1_500, -100),
                interval(8, 2_900, 2_900),
                interval(2, 4_000, 6_000),
                interval(6, i64::MAX - 10, i64::MAX),
            ],
            vec![interval(2, 0, 7_000), interval(1, 200, 300)],
            vec![interval(2, 900, 300), interval(1, 2_000, 3_000)],
            vec![interval(1, 2_000, 3_000), interval(3, -300, -100)],
        ];
        for (i, intervals) in cases.iter().enumerate() {
            let speakers = SpeakerTimeline::new(intervals);
            if i < 2 {
                assert!(matches!(speakers, SpeakerTimeline::Ordered(_)));
            } else if i == 3 {
                assert!(matches!(speakers, SpeakerTimeline::Full(_)));
            } else {
                assert!(matches!(speakers, SpeakerTimeline::Runs(_)));
            }
            for start in [i64::MIN, i64::MIN + 1, i64::MAX - 1, i64::MAX]
                .into_iter()
                .chain((-3_000..8_000).step_by(37))
                .chain([
                    450, 1_399, 1_400, 1_401, 2_499, 2_500, 2_501, 7_499, 7_500, 7_501,
                ])
            {
                for width in [-5, 0, 1, 50, 900, 3_000] {
                    let timed = word("", start, start.saturating_add(width));
                    for cap in [None, Some(2)] {
                        assert_eq!(
                            best_speaker_for_word(
                                &timed,
                                speakers.candidate_sets(&timed).flatten(),
                                cap
                            ),
                            best_speaker_for_word(&timed, intervals.iter(), cap),
                            "case={i} start={start} width={width} cap={cap:?}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn two_hour_ordered_timeline_bounds_scoring_work() {
        let intervals: Vec<_> = (0..1_800)
            .map(|i| interval(1, i * 4_000, (i + 1) * 4_000))
            .collect();
        let speakers = SpeakerTimeline::new(&intervals);
        let visits: usize = (0..18_000)
            .map(|i| {
                let t = i * 400;
                speakers
                    .candidate_sets(&word("", t, t + 300))
                    .map(<[_]>::len)
                    .sum::<usize>()
            })
            .sum();
        assert_eq!(visits, 32_392); // Full scorer visited 32,400,000 intervals.
    }

    #[test]
    fn native_speaker_major_output_is_bounded_without_reordering_ties() {
        let intervals: Vec<_> = (0..4)
            .flat_map(|speaker| {
                (speaker..1_800).step_by(4).map(move |i| {
                    let t = i64::from(i);
                    interval(speaker + 1, t * 4_000, (t + 1) * 4_000)
                })
            })
            .collect();
        let speakers = SpeakerTimeline::new(&intervals);
        assert!(matches!(&speakers, SpeakerTimeline::Runs(groups) if groups.len() == 4));
        let visits: usize = (0..18_000)
            .map(|i| {
                let time = i * 400;
                speakers
                    .candidate_sets(&word("", time, time + 300))
                    .map(<[_]>::len)
                    .sum::<usize>()
            })
            .sum();
        assert_eq!(visits, 32_392);

        let overlapping = [
            interval(3, 5_000, 6_000),
            interval(3, 7_000, 8_000),
            interval(1, 5_000, 6_000),
            interval(1, 7_000, 8_000),
        ];
        let speakers = SpeakerTimeline::new(&overlapping);
        for (start, end) in [(5_100, 5_200), (6_400, 6_600)] {
            let w = word("", start, end);
            assert_eq!(
                best_speaker_for_word(&w, speakers.candidate_sets(&w).flatten(), None),
                3
            );
        }
        let shuffled: Vec<_> = (0..32).rev().map(|t| interval(1, t, t)).collect();
        assert!(matches!(
            SpeakerTimeline::new(&shuffled),
            SpeakerTimeline::Full(_)
        ));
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
