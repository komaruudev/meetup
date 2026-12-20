pub mod postprocess;
pub mod trie;

use serde::{Deserialize, Serialize};

use crate::error::{AppResult, MeetupError};

/// Single meetup glossary entry with canonical spelling and optional spoken/Cyrillic aliases.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VocabEntry {
    pub canonical: String,
    pub aliases: Vec<String>,
}

/// Named collection of technical terms that can be toggled before transcription.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VocabProfile {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub entries: Vec<VocabEntry>,
    pub updated_at: i64,
}

/// Parse plain-text glossary lines supporting both canonical terms (`Orukeet`)
/// and alias syntax (`Kubernetes | кубернетес, кубер, к8с`).
#[must_use]
pub fn parse_entries_from_text(input: &str) -> Vec<VocabEntry> {
    let mut entries = Vec::new();

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        if let Some((left, right)) = line.split_once('|') {
            let canonical = left.trim();
            if canonical.is_empty() {
                continue;
            }
            let aliases: Vec<String> = right
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            entries.push(VocabEntry {
                canonical: canonical.to_string(),
                aliases,
            });
        } else {
            entries.push(VocabEntry {
                canonical: line.to_string(),
                aliases: Vec::new(),
            });
        }
    }

    entries
}

/// Format entries back to the clean human-editable plain-text format.
#[must_use]
pub fn format_entries_to_text(entries: &[VocabEntry]) -> String {
    let mut out = String::with_capacity(entries.len() * 32);
    for (idx, entry) in entries.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&entry.canonical);
        if !entry.aliases.is_empty() {
            out.push_str(" | ");
            for (a_idx, alias) in entry.aliases.iter().enumerate() {
                if a_idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(alias);
            }
        }
    }
    out
}

/// Import vocabulary entries from either `.json` or `.txt` content.
///
/// # Errors
/// Returns [`MeetupError::InvalidInput`] if JSON parsing fails on JSON content.
pub fn import_entries(content: &str, is_json: bool) -> AppResult<Vec<VocabEntry>> {
    if is_json {
        let trimmed = content.trim();
        if let Ok(entries) = serde_json::from_str::<Vec<VocabEntry>>(trimmed) {
            return Ok(entries);
        }
        if let Ok(profile) = serde_json::from_str::<VocabProfile>(trimmed) {
            return Ok(profile.entries);
        }
        return Err(MeetupError::InvalidInput(
            "ожидался JSON-массив терминов или профиль словаря".to_string(),
        ));
    }
    Ok(parse_entries_from_text(content))
}

/// Collect active vocabulary entries across all enabled profiles, deduplicated by canonical form.
#[must_use]
pub fn collect_active_entries(profiles: &[VocabProfile]) -> Vec<VocabEntry> {
    let mut merged: Vec<VocabEntry> = Vec::new();

    for profile in profiles.iter().filter(|p| p.enabled) {
        for entry in &profile.entries {
            if let Some(existing) = merged
                .iter_mut()
                .find(|m| m.canonical.eq_ignore_ascii_case(&entry.canonical))
            {
                for alias in &entry.aliases {
                    if !existing
                        .aliases
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(alias))
                    {
                        existing.aliases.push(alias.clone());
                    }
                }
            } else {
                merged.push(entry.clone());
            }
        }
    }

    merged
}

/// Seed calm built-in meetup profiles for first launch.
#[must_use]
pub fn default_profiles(now_ts: i64) -> Vec<VocabProfile> {
    vec![
        VocabProfile {
            id: "profile-rust-meetup".to_string(),
            name: "rust митап".to_string(),
            enabled: true,
            entries: parse_entries_from_text(
                "Rust | раст, раста\n\
                 Tokio | токио, токийо\n\
                 borrow checker | борроу чекер, бороу чекер\n\
                 Cargo | карго\n\
                 Clippy | клиппи\n\
                 Tauri | таури\n\
                 Svelte | свелт, свелте\n\
                 serde | серде\n\
                 async/await | асинк эвейт, асинк авэйт",
            ),
            updated_at: now_ts,
        },
        VocabProfile {
            id: "profile-devops-k8s".to_string(),
            name: "devops и k8s".to_string(),
            enabled: false,
            entries: parse_entries_from_text(
                "Kubernetes | кубернетес, кубер, к8с\n\
                 ClickHouse | кликхаус, клик хаус\n\
                 Docker | докер\n\
                 Prometheus | прометеус, прометей\n\
                 Grafana | графана\n\
                 Terraform | терраформ\n\
                 Helm | хелм\n\
                 PostgreSQL | постгрес, постгре",
            ),
            updated_at: now_ts,
        },
        VocabProfile {
            id: "profile-ml-ai".to_string(),
            name: "ml и нейросети".to_string(),
            enabled: false,
            entries: parse_entries_from_text(
                "Orukeet | орукит, орукиит\n\
                 Parakeet | паракит\n\
                 GGUF | ггюф, джиджиюэф\n\
                 GGML | ггмл, джиджиэмэл\n\
                 Vulkan | вулкан\n\
                 Sortformer | сортформер\n\
                 Silero VAD | силеро вад, силеро\n\
                 Transformer | трансформер\n\
                 PyTorch | пайторч",
            ),
            updated_at: now_ts,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_and_alias_lines() -> Result<(), Box<dyn std::error::Error>> {
        let text = "# comment\nOrukeet\nKubernetes | кубернетес, кубер, к8с\n\nborrow checker | борроу чекер";
        let entries = parse_entries_from_text(text);
        let [orukeet, kubernetes, borrow] = entries.as_slice() else {
            return Err("expected three glossary entries".into());
        };
        assert_eq!(orukeet.canonical, "Orukeet");
        assert_eq!(orukeet.aliases, Vec::<String>::new());
        assert_eq!(kubernetes.canonical, "Kubernetes");
        assert_eq!(kubernetes.aliases, vec!["кубернетес", "кубер", "к8с"]);
        assert_eq!(borrow.canonical, "borrow checker");
        assert_eq!(borrow.aliases, vec!["борроу чекер"]);
        Ok(())
    }

    #[test]
    fn roundtrips_text_formatting() {
        let original = vec![
            VocabEntry {
                canonical: "Tokio".to_string(),
                aliases: vec!["токио".to_string()],
            },
            VocabEntry {
                canonical: "ClickHouse".to_string(),
                aliases: vec![],
            },
        ];
        let rendered = format_entries_to_text(&original);
        assert_eq!(rendered, "Tokio | токио\nClickHouse");
        assert_eq!(parse_entries_from_text(&rendered), original);
    }
}
