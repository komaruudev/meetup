use std::collections::HashMap;

use crate::vocabulary::VocabEntry;

/// Node inside the BPE/piece prefix trie for stage-1 shallow-fusion hotword boosting.
#[derive(Debug, Default)]
struct TrieNode {
    id: usize,
    is_terminal: bool,
    boost_weight: f32,
}

/// Capitalized + lowercase token prefix trie used to feed priority vocabulary into
/// TDT decoders (`RunOptions::vocabulary`) and score shallow-fusion token prefixes.
#[derive(Debug)]
pub struct BpePrefixTrie {
    // Only prefix states with outgoing transitions require a child map.
    children: HashMap<usize, HashMap<String, TrieNode>>,
    state_count: usize,
    boost_strength: f32,
    priority_terms: Vec<String>,
}

impl BpePrefixTrie {
    /// Build a prefix trie from active meetup glossary entries with capitalized and lowercase variants.
    #[must_use]
    pub fn build(entries: &[VocabEntry], boost_strength: f32) -> Self {
        let clamped_strength = boost_strength.clamp(0.0, 1.0);
        let mut trie = Self {
            children: HashMap::new(),
            state_count: 1,
            boost_strength: clamped_strength,
            priority_terms: Vec::with_capacity(entries.len() * 2),
        };

        if clamped_strength <= f32::EPSILON {
            return trie;
        }

        for entry in entries {
            let canonical = entry.canonical.trim();
            if canonical.is_empty() {
                continue;
            }
            trie.insert_phrase_with_casing_variants(canonical, clamped_strength);
            trie.push_unique_term(canonical);

            for alias in &entry.aliases {
                let alias_trimmed = alias.trim();
                if !alias_trimmed.is_empty() {
                    // Aliases get a gentle secondary boost so decoder hypotheses don't drop phonetic forms
                    // that stage-2 post-processing will snap to the canonical term.
                    trie.insert_phrase_with_casing_variants(alias_trimmed, clamped_strength * 0.75);
                }
            }
        }

        trie
    }

    /// Priority vocabulary list formatted for `transcribe_cpp::RunOptions::vocabulary`.
    #[must_use]
    pub fn decoder_vocabulary(&self) -> &[String] {
        &self.priority_terms
    }

    /// Configured shallow-fusion boost strength (`0.0..=1.0`).
    #[must_use]
    pub const fn boost_strength(&self) -> f32 {
        self.boost_strength
    }

    /// Look up the shallow-fusion logit bonus for a sequence of BPE/word tokens.
    #[must_use]
    pub fn score_prefix(&self, tokens: &[&str]) -> f32 {
        if tokens.is_empty() || self.boost_strength <= f32::EPSILON {
            return 0.0;
        }
        let mut cursor = 0;
        let mut matched = None;
        for &piece in tokens {
            let Some(node) = self
                .children
                .get(&cursor)
                .and_then(|children| children.get(piece))
            else {
                return 0.0;
            };
            cursor = node.id;
            matched = Some(node);
        }
        let Some(node) = matched else {
            return 0.0;
        };
        if node.is_terminal {
            node.boost_weight
        } else {
            // Partial prefix continuation receives a smaller lookahead bonus.
            node.boost_weight * 0.5
        }
    }

    /// Total number of trie states allocated (useful for diagnostics/tests).
    #[must_use]
    pub const fn state_count(&self) -> usize {
        self.state_count
    }

    fn insert_phrase_with_casing_variants(&mut self, phrase: &str, weight: f32) {
        // 1. Exact canonical casing (e.g. "ClickHouse", "Kubernetes", "borrow checker")
        self.insert_tokens(phrase, weight);

        // 2. Lowercase variant (e.g. "clickhouse", "kubernetes")
        let lower = phrase.to_lowercase();
        if lower != phrase {
            self.insert_tokens(&lower, weight * 0.95);
        }

        // 3. Sentence-initial capitalized variant (e.g. "Borrow checker")
        let capitalized = capitalize_first(&lower);
        if capitalized != phrase && capitalized != lower {
            self.insert_tokens(&capitalized, weight * 0.95);
        }
    }

    fn insert_tokens(&mut self, phrase: &str, weight: f32) {
        let mut cursor = 0;
        let mut pieces = split_subword_pieces(phrase).peekable();
        while let Some(piece) = pieces.next() {
            let children = self.children.entry(cursor).or_default();
            let node = if let Some(node) = children.get_mut(piece) {
                node
            } else {
                let id = self.state_count;
                self.state_count += 1;
                children.entry(piece.to_string()).or_insert(TrieNode {
                    id,
                    is_terminal: false,
                    boost_weight: 0.0,
                })
            };
            node.boost_weight = node.boost_weight.max(weight);
            node.is_terminal |= pieces.peek().is_none();
            cursor = node.id;
        }
    }

    fn push_unique_term(&mut self, term: &str) {
        if !self.priority_terms.iter().any(|t| t == term) {
            self.priority_terms.push(term.to_string());
        }
    }
}

/// Split a phrase into word/subword pieces suitable for shallow-fusion prefix matching.
fn split_subword_pieces(phrase: &str) -> impl Iterator<Item = &str> {
    phrase
        .split(|c: char| c.is_whitespace() || c == '-' || c == '/' || c == '_')
        .filter(|s| !s.is_empty())
}

fn capitalize_first(input: &str) -> String {
    let mut chars = input.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(input.len() + 2);
    for upper in first.to_uppercase() {
        out.push(upper);
    }
    out.push_str(chars.as_str());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trie_indexes_canonical_lowercase_and_capitalized_variants() {
        let entries = vec![VocabEntry {
            canonical: "ClickHouse".to_string(),
            aliases: vec!["кликхаус".to_string()],
        }];
        let trie = BpePrefixTrie::build(&entries, 0.8);

        assert!((trie.score_prefix(&["ClickHouse"]) - 0.8).abs() < 1e-5);
        assert!(trie.score_prefix(&["clickhouse"]) > 0.7);
        assert!(trie.score_prefix(&["Clickhouse"]) > 0.7);
        assert!(trie.score_prefix(&["кликхаус"]) > 0.5);
        assert!(trie.score_prefix(&["unknown"]).abs() < f32::EPSILON);
        assert_eq!(trie.decoder_vocabulary(), &["ClickHouse"]);
    }

    #[test]
    fn zero_strength_disables_boosting() {
        let entries = vec![VocabEntry {
            canonical: "Kubernetes".to_string(),
            aliases: vec![],
        }];
        let trie = BpePrefixTrie::build(&entries, 0.0);
        assert_eq!(trie.decoder_vocabulary(), Vec::<String>::new());
        assert!(trie.score_prefix(&["Kubernetes"]).abs() < f32::EPSILON);
    }
}
