use std::collections::HashSet;
use std::path::Path;

use crate::domain::{
    now_iso8601, ForgetReport, ItemType, MemoryItem, NewEvent, NewMemoryItem, ScopeUri,
    VerificationStatus,
};
use crate::error::Result;
use crate::retrieval::render_standing_rules_markdown;
use crate::store::MemoryStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastPathDirective {
    Remember { content: String, item_type: ItemType },
    Forget { target: String },
    None,
}

#[derive(Debug, Clone)]
pub enum FastPathOutcome {
    None,
    Remembered {
        item: MemoryItem,
        superseded_id: Option<String>,
    },
    Forgotten {
        target: String,
        report: ForgetReport,
    },
}

const FORGET_PREFIXES: &[&str] = &[
    "forget about ",
    "forget that ",
    "forget ",
    "delete memory about ",
    "delete memory ",
    "remove memory about ",
    "remove memory ",
    "erase memory ",
    "lupakan tentang ",
    "lupakan bahwa ",
    "lupakan ",
    "hapus memori tentang ",
    "hapus memori ",
    "hapus ingatan ",
];

const RULE_PREFIXES: &[(&str, ItemType)] = &[
    ("remember:", ItemType::StandingRule),
    ("remember that ", ItemType::StandingRule),
    ("remember to ", ItemType::StandingRule),
    ("always ", ItemType::StandingRule),
    ("never ", ItemType::StandingRule),
    ("from now on,", ItemType::StandingRule),
    ("from now on ", ItemType::StandingRule),
    ("i prefer ", ItemType::Preference),
    ("my preference is ", ItemType::Preference),
    ("ingat:", ItemType::StandingRule),
    ("ingat bahwa ", ItemType::StandingRule),
    ("ingat ya,", ItemType::StandingRule),
    ("ingat ya ", ItemType::StandingRule),
    ("selalu ", ItemType::StandingRule),
    ("jangan pernah ", ItemType::StandingRule),
    ("mulai sekarang,", ItemType::StandingRule),
    ("mulai sekarang ", ItemType::StandingRule),
    ("saya lebih suka ", ItemType::Preference),
    ("aku lebih suka ", ItemType::Preference),
];

const QUESTION_EXCLUDES: &[&str] = &[
    "remember when ",
    "remember what ",
    "remember where ",
    "remember who ",
    "remember how ",
    "ingat gak ",
    "ingat nggak ",
    "ingat tidak ",
    "ingat kapan ",
];

pub fn detect_directive(user_input: &str) -> FastPathDirective {
    let trimmed = user_input.trim();
    if trimmed.is_empty() || trimmed.ends_with('?') {
        return FastPathDirective::None;
    }

    let lower = trimmed.to_lowercase();
    for exclude in QUESTION_EXCLUDES {
        if lower.starts_with(exclude) {
            return FastPathDirective::None;
        }
    }

    for prefix in FORGET_PREFIXES {
        if lower.starts_with(prefix) {
            let rest = trimmed
                .get(prefix.len()..)
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .trim_matches('\'');
            if !rest.is_empty() {
                return FastPathDirective::Forget {
                    target: rest.to_string(),
                };
            }
        }
    }

    for &(prefix, item_type) in RULE_PREFIXES {
        if lower.starts_with(prefix) {
            let keep_full = matches!(
                prefix,
                "always " | "never " | "selalu " | "jangan pernah " | "i prefer " | "saya lebih suka " | "aku lebih suka "
            );
            let extracted = if keep_full {
                trimmed
            } else {
                trimmed.get(prefix.len()..).unwrap_or("").trim()
            };
            if extracted.len() >= 4 {
                return FastPathDirective::Remember {
                    content: extracted.to_string(),
                    item_type,
                };
            }
        }
    }

    FastPathDirective::None
}

pub fn execute_fast_path(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    session_id: &str,
    user_input: &str,
    rules_md_path: Option<&Path>,
) -> Result<FastPathOutcome> {
    match detect_directive(user_input) {
        FastPathDirective::None => Ok(FastPathOutcome::None),
        FastPathDirective::Forget { target } => {
            let report = store.forget_matching(&target, scope_uri)?;
            if let Some(path) = rules_md_path {
                sync_standing_rules_file(store, scope_uri, path)?;
            }
            Ok(FastPathOutcome::Forgotten { target, report })
        }
        FastPathDirective::Remember { content, item_type } => {
            let event = store.append_event(NewEvent {
                session_id: session_id.to_string(),
                scope_uri: scope_uri.clone(),
                author_id: "user".to_string(),
                content_raw: user_input.trim().to_string(),
                occurred_at: None,
                verification_status: VerificationStatus::UserConfirmed,
                idempotency_key: None,
            })?;
            store.mark_events_consolidated(std::slice::from_ref(&event.id), &now_iso8601())?;

            let superseded_id = find_supersede_candidate(store, scope_uri, item_type, &content)?;
            let item = store.insert_item(NewMemoryItem {
                item_type,
                scope_uri: scope_uri.clone(),
                content,
                source_event_ids: vec![event.id],
                valid_from: Some(event.occurred_at),
                valid_to: None,
                supersedes_id: superseded_id.clone(),
                confidence: 1.0,
                verification_status: VerificationStatus::UserConfirmed,
            })?;

            if let Some(path) = rules_md_path {
                sync_standing_rules_file(store, scope_uri, path)?;
            }

            Ok(FastPathOutcome::Remembered {
                item,
                superseded_id,
            })
        }
    }
}

pub fn sync_standing_rules_file(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    rules_md_path: &Path,
) -> Result<()> {
    let rules = store.list_active_standing_rules(scope_uri, 150)?;
    let markdown = render_standing_rules_markdown(&rules);
    if let Some(parent) = rules_md_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp_path = rules_md_path.with_extension("md.tmp");
    std::fs::write(&tmp_path, markdown)?;
    std::fs::rename(&tmp_path, rules_md_path)?;
    Ok(())
}

fn find_supersede_candidate(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    new_content: &str,
) -> Result<Option<String>> {
    let existing = store.list_active_items_by_type(scope_uri, item_type, 50)?;
    let new_tokens = meaningful_tokens(new_content);
    if new_tokens.len() < 2 {
        return Ok(None);
    }

    let mut best: Option<(String, f64)> = None;
    for item in existing {
        let old_tokens = meaningful_tokens(&item.content);
        if old_tokens.is_empty() {
            continue;
        }
        let intersection = new_tokens.intersection(&old_tokens).count();
        let union = new_tokens.union(&old_tokens).count();
        let jaccard = (intersection as f64) / (union as f64);
        if jaccard >= 0.45 && best.as_ref().is_none_or(|(_, s)| jaccard > *s) {
            best = Some((item.id, jaccard));
        }
    }
    Ok(best.map(|(id, _)| id))
}

fn meaningful_tokens(text: &str) -> HashSet<String> {
    const STOPWORDS: &[&str] = &[
        "always", "never", "use", "dont", "prefer", "with", "that", "this", "from", "selalu",
        "jangan", "pernah", "pakai", "gunakan", "saya", "aku", "lebih", "suka", "untuk", "yang",
    ];
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|t| t.to_lowercase())
        .filter(|t| t.len() >= 3 && !STOPWORDS.contains(&t.as_str()))
        .collect()
}
