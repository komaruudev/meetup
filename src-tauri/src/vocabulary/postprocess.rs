use crate::diarization::TimedWord;
use crate::vocabulary::VocabEntry;
use num_traits::ToPrimitive;

/// Pre-indexed pattern for fast, allocation-conscious stage-2 fuzzy & cross-script matching.
#[derive(Debug, Clone)]
struct CompiledPattern {
    canonical: String,
    /// Normalized lowercase words of this pattern (1..=3 words).
    tokens: Vec<String>,
    /// Joined normalized lowercase string without spaces.
    compact_norm: String,
    /// Cross-script phonetic Latin skeleton (Cyrillic transliterated to Latin).
    phonetic_latin: String,
    /// Character 3-grams of `phonetic_latin` for fast pre-filtering.
    trigrams: Vec<[char; 3]>,
    /// True if this pattern came from an explicit alias (exact/high confidence match).
    is_alias: bool,
}

/// Stage-2 fuzzy & cross-script post-processor for meetup transcripts.
#[derive(Debug)]
pub struct VocabPostProcessor {
    patterns: Vec<CompiledPattern>,
    max_ngram: usize,
    strength: f32,
}

impl VocabPostProcessor {
    /// Compile active glossary entries into an in-memory phonetic + n-gram matcher.
    #[must_use]
    pub fn compile(entries: &[VocabEntry], strength: f32) -> Self {
        let clamped = strength.clamp(0.0, 1.0);
        let mut patterns = Vec::with_capacity(entries.len() * 3);
        let mut max_ngram = 1_usize;

        for entry in entries {
            let canonical = entry.canonical.trim();
            if canonical.is_empty() {
                continue;
            }
            if let Some(pat) = compile_single(canonical, canonical, false) {
                max_ngram = max_ngram.max(pat.tokens.len());
                patterns.push(pat);
            }
            for alias in &entry.aliases {
                let alias_trimmed = alias.trim();
                if alias_trimmed.is_empty() {
                    continue;
                }
                if let Some(pat) = compile_single(canonical, alias_trimmed, true) {
                    max_ngram = max_ngram.max(pat.tokens.len());
                    patterns.push(pat);
                }
            }
        }

        // Prefer longer n-grams first so "Silero VAD" wins over "Silero".
        patterns.sort_by(|a, b| {
            b.tokens
                .len()
                .cmp(&a.tokens.len())
                .then_with(|| b.is_alias.cmp(&a.is_alias))
        });

        Self {
            patterns,
            max_ngram: max_ngram.min(4),
            strength: clamped,
        }
    }

    /// Apply glossary replacements across timed words while preserving exact `[start_ms, end_ms]`
    /// boundaries and surrounding punctuation.
    #[must_use]
    pub fn apply(&self, words: &[TimedWord]) -> Vec<TimedWord> {
        if self.patterns.is_empty() || self.strength <= f32::EPSILON || words.is_empty() {
            return words.to_vec();
        }

        let mut out = Vec::with_capacity(words.len());
        let mut remaining = words;

        // Higher boost strength relaxes fuzzy threshold slightly while staying conservative
        // against false positives on short everyday words.
        let min_similarity = self.strength.mul_add(-0.10, 0.88); // 0.78..=0.88

        while let Some((first, rest)) = remaining.split_first() {
            let max_span = self.max_ngram.min(remaining.len());
            let matched = (1..=max_span).rev().find_map(|span| {
                let (window, tail) = remaining.split_at_checked(span)?;
                Some((
                    window.last()?,
                    tail,
                    self.match_window(window, min_similarity)?,
                ))
            });
            if let Some((last, tail, canonical)) = matched {
                let (lead_punct, _, _) = split_punctuation(&first.text);
                let (_, _, trail_punct) = split_punctuation(&last.text);

                let mut replaced_text =
                    String::with_capacity(lead_punct.len() + canonical.len() + trail_punct.len());
                replaced_text.push_str(lead_punct);
                replaced_text.push_str(canonical);
                replaced_text.push_str(trail_punct);

                out.push(TimedWord {
                    text: replaced_text,
                    start_ms: first.start_ms,
                    end_ms: last.end_ms,
                    speaker_id: first.speaker_id,
                });
                remaining = tail;
            } else {
                out.push(first.clone());
                remaining = rest;
            }
        }

        out
    }

    fn match_window(&self, window: &[TimedWord], min_similarity: f32) -> Option<&str> {
        let span = window.len();
        let mut compact = String::with_capacity(span * 12);
        let mut norm_tokens: Vec<String> = Vec::with_capacity(span);

        for word in window {
            let (_, core, _) = split_punctuation(&word.text);
            let norm = normalize_word(core);
            if norm.is_empty() {
                return None;
            }
            compact.push_str(&norm);
            norm_tokens.push(norm);
        }

        // Guard against replacing tiny 1-2 character Russian prepositions unless exact alias.
        let char_len = compact.chars().count();
        let phonetic = to_phonetic_latin(&compact);
        let query_trigrams = build_trigrams(&phonetic);

        let mut best_score = 0.0_f32;
        let mut best_canonical: Option<&str> = None;

        for pat in &self.patterns {
            let is_merged_two_word = span == 2 && pat.tokens.len() == 1;
            if pat.tokens.len() != span && !is_merged_two_word {
                continue;
            }

            if is_merged_two_word {
                // Only merge 2 spoken words into a 1-word camelCase canonical (e.g. "клик хаус" -> "ClickHouse")
                // when both words are substantive (>= 3 chars) and match the exact phonetic skeleton,
                // preventing stray 1-2 char Russian prepositions ("в", "и", "на") from being swallowed.
                let both_substantive = norm_tokens.iter().all(|t| t.chars().count() >= 3);
                if both_substantive
                    && (pat.compact_norm == compact || pat.phonetic_latin == phonetic)
                {
                    return Some(pat.canonical.as_str());
                }
                continue;
            }

            // 1. Exact normalized match (handles explicit aliases like "к8с" -> "Kubernetes").
            if pat.tokens == norm_tokens {
                return Some(pat.canonical.as_str());
            }
            if pat.compact_norm == compact && (pat.is_alias || char_len >= 3) {
                return Some(pat.canonical.as_str());
            }

            // Avoid fuzzy matching very short tokens (<4 chars) to prevent false positives.
            if char_len < 4 || pat.phonetic_latin.chars().count() < 4 {
                continue;
            }

            // 2. Exact cross-script phonetic match (e.g. "кубернетес" == "kubernetes").
            if pat.phonetic_latin == phonetic {
                return Some(pat.canonical.as_str());
            }

            // 3. Fast trigram Jaccard pre-filter before edit distance.
            let Some(jaccard) = trigram_jaccard(&query_trigrams, &pat.trigrams) else {
                continue;
            };
            if jaccard < 0.25 {
                continue;
            }

            let Some(sim) = normalized_similarity(&phonetic, &pat.phonetic_latin) else {
                continue;
            };
            let combined = sim.mul_add(0.78, jaccard * 0.22);
            if combined >= min_similarity && combined > best_score {
                best_score = combined;
                best_canonical = Some(pat.canonical.as_str());
            }
        }

        best_canonical
    }
}

fn compile_single(canonical: &str, surface: &str, is_alias: bool) -> Option<CompiledPattern> {
    let tokens: Vec<String> = surface
        .split_whitespace()
        .map(|w| {
            let (_, core, _) = split_punctuation(w);
            normalize_word(core)
        })
        .filter(|s| !s.is_empty())
        .collect();

    if tokens.is_empty() || tokens.len() > 4 {
        return None;
    }

    let mut compact_norm = String::with_capacity(surface.len());
    for t in &tokens {
        compact_norm.push_str(t);
    }
    let phonetic_latin = to_phonetic_latin(&compact_norm);
    let trigrams = build_trigrams(&phonetic_latin);

    Some(CompiledPattern {
        canonical: canonical.to_string(),
        tokens,
        compact_norm,
        phonetic_latin,
        trigrams,
        is_alias,
    })
}

/// Separate leading and trailing punctuation so replacements never eat commas or periods.
#[must_use]
pub fn split_punctuation(word: &str) -> (&str, &str, &str) {
    let mut chars = word.char_indices();
    let Some((start, _)) = chars.find(|(_, ch)| ch.is_alphanumeric()) else {
        return (word, "", "");
    };
    let (leading, inner) = word.split_at(start);
    let core = inner.trim_end_matches(|ch: char| !ch.is_alphanumeric());
    let (_, trailing) = inner.split_at(core.len());
    (leading, core, trailing)
}

fn normalize_word(core: &str) -> String {
    let mut out = String::with_capacity(core.len());
    for ch in core.chars().flat_map(char::to_lowercase) {
        if ch == 'ё' {
            out.push('е');
        } else if ch.is_alphanumeric() {
            out.push(ch);
        }
    }
    out
}

/// Phonetic Russian Cyrillic -> simplified Latin skeleton for cross-script matching
/// (e.g. "кубернетес" -> "kubernetis", "кликхаус" -> "klikhaus", "`ClickHouse`" -> "klikhaus").
#[must_use]
pub fn to_phonetic_latin(input: &str) -> String {
    let mut raw = String::with_capacity(input.len() + 4);
    for ch in input.chars().flat_map(char::to_lowercase) {
        match ch {
            'а' => raw.push('a'),
            'б' => raw.push('b'),
            'в' | 'w' => raw.push('v'),
            'г' => raw.push('g'),
            'д' => raw.push('d'),
            'е' | 'э' | 'ё' => raw.push('e'),
            'ж' => raw.push_str("zh"),
            'з' | 'с' | 'z' => raw.push('s'),
            'и' | 'й' | 'ы' | 'y' => raw.push('i'),
            'к' | 'c' | 'q' => raw.push('k'),
            'л' => raw.push('l'),
            'м' => raw.push('m'),
            'н' => raw.push('n'),
            'о' => raw.push('o'),
            'п' => raw.push('p'),
            'р' => raw.push('r'),
            'т' => raw.push('t'),
            'у' => raw.push('u'),
            'ф' => raw.push('f'),
            'х' => raw.push('h'),
            'ц' => raw.push_str("ts"),
            'ч' => raw.push_str("ch"),
            'ш' | 'щ' => raw.push_str("sh"),
            'ю' => raw.push_str("yu"),
            'я' => raw.push_str("ya"),
            'ъ' | 'ь' => {}
            other if other.is_ascii_alphanumeric() => raw.push(other),
            _ => {}
        }
    }

    // Collapse double letters and common English silent/diphthong pairs for tighter cross-script alignment.
    let collapsed = raw
        .replace("ck", "k")
        .replace("ou", "au")
        .replace("oo", "u")
        .replace("ee", "i")
        .replace("ph", "f")
        .replace("th", "t");

    let mut deduped = String::with_capacity(collapsed.len());
    let mut prev: Option<char> = None;
    for ch in collapsed.chars() {
        if prev != Some(ch) {
            deduped.push(ch);
            prev = Some(ch);
        }
    }

    // Drop silent trailing English 'e' (e.g. "house" -> "haus", "crate" -> "krat").
    if deduped.len() > 3 && deduped.ends_with('e') {
        deduped.pop();
    }
    deduped
}

fn build_trigrams(s: &str) -> Vec<[char; 3]> {
    let mut chars = s.chars();
    let (Some(mut first), Some(mut second)) = (chars.next(), chars.next()) else {
        return Vec::new();
    };
    let mut grams = Vec::with_capacity(chars.size_hint().0);
    for third in chars {
        grams.push([first, second, third]);
        first = second;
        second = third;
    }
    grams.sort_unstable();
    grams.dedup();
    grams
}

// Both scores are normalized model inputs, not lengths used to address memory.
fn trigram_jaccard(a: &[[char; 3]], b: &[[char; 3]]) -> Option<f32> {
    if a.is_empty() || b.is_empty() {
        return Some(0.0);
    }
    let mut left = a.iter().peekable();
    let mut right = b.iter().peekable();
    let mut common = 0_usize;
    while let (Some(x), Some(y)) = (left.peek(), right.peek()) {
        match x.cmp(y) {
            std::cmp::Ordering::Equal => {
                common += 1;
                left.next();
                right.next();
            }
            std::cmp::Ordering::Less => {
                left.next();
            }
            std::cmp::Ordering::Greater => {
                right.next();
            }
        }
    }
    let union = (a.len() - common) + b.len();
    Some(common.to_f32()? / union.to_f32()?)
}

fn normalized_similarity(a: &str, b: &str) -> Option<f32> {
    // The phonetic skeleton contains ASCII exclusively; one byte equals one character.
    let max_len = a.len().max(b.len());
    if max_len == 0 {
        return Some(1.0);
    }
    let distance = levenshtein(a.as_bytes(), b.as_bytes());
    Some(1.0 - distance.to_f32()? / max_len.to_f32()?)
}

fn levenshtein(a: &[u8], b: &[u8]) -> usize {
    // Strip the always-known first column; update the remaining row in place.
    let mut row: Vec<usize> = (1..=b.len()).collect();
    let mut last = b.len();
    for (i, &left) in a.iter().enumerate() {
        let mut diagonal = i;
        last = i + 1;
        for (cell, &right) in row.iter_mut().zip(b) {
            let above = *cell;
            last = (above + 1)
                .min(last + 1)
                .min(diagonal + usize::from(left != right));
            *cell = last;
            diagonal = above;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vocabulary::parse_entries_from_text;

    fn w(text: &str, start_ms: i64, end_ms: i64) -> TimedWord {
        TimedWord {
            text: text.to_string(),
            start_ms,
            end_ms,
            speaker_id: 1,
        }
    }

    #[test]
    fn replaces_cyrillic_aliases_and_preserves_punctuation_and_timestamps(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let entries = parse_entries_from_text(
            "Kubernetes | кубернетес, кубер, к8с\n\
             borrow checker | борроу чекер\n\
             ClickHouse | кликхаус",
        );
        let pp = VocabPostProcessor::compile(&entries, 0.7);
        let words = vec![
            w("Мы", 0, 200),
            w("подняли", 200, 500),
            w("кубернетес,", 500, 1100),
            w("и", 1100, 1200),
            w("борроу", 1200, 1600),
            w("чекер", 1600, 2000),
            w("в", 2000, 2100),
            w("кликхаус.", 2100, 2800),
        ];

        let fixed = pp.apply(&words);
        let [_, _, kubernetes, _, borrow, _, clickhouse] = fixed.as_slice() else {
            return Err("expected seven output words".into());
        };
        assert_eq!(kubernetes.text, "Kubernetes,");
        assert_eq!(kubernetes.start_ms, 500);
        assert_eq!(kubernetes.end_ms, 1100);

        assert_eq!(borrow.text, "borrow checker");
        assert_eq!(borrow.start_ms, 1200);
        assert_eq!(borrow.end_ms, 2000);

        assert_eq!(clickhouse.text, "ClickHouse.");
        assert_eq!(clickhouse.start_ms, 2100);
        assert_eq!(clickhouse.end_ms, 2800);
        Ok(())
    }

    #[test]
    fn cross_script_fuzzy_matches_even_without_explicit_alias(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let entries = parse_entries_from_text("ClickHouse\nPrometheus");
        let pp = VocabPostProcessor::compile(&entries, 0.8);
        let words = vec![w("кликхауз", 100, 600), w("прометеус", 700, 1200)];
        let fixed = pp.apply(&words);
        let [clickhouse, prometheus] = fixed.as_slice() else {
            return Err("expected two output words".into());
        };
        assert_eq!(clickhouse.text, "ClickHouse");
        assert_eq!(prometheus.text, "Prometheus");
        Ok(())
    }
}
