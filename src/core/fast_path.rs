use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

use crate::core::domain::{
    now_iso8601, ActorRole, ForgetReport, ItemType, MemoryItem, NewEvent, NewMemoryItem, ScopeUri,
    VerificationStatus,
};
use crate::core::error::Result;
use crate::core::governance::{resolve_crt_conflict, trust_domain_key, CrtDecision, IncomingClaim};
use crate::core::similarity::find_supersede_candidate_item;
use crate::retrieval::render::render_standing_rules_markdown;
use crate::store::MemoryStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastPathDirective {
    Remember {
        content: String,
        item_type: ItemType,
    },
    Forget {
        target: String,
    },
    None,
}

#[derive(Debug, Clone)]
pub enum FastPathOutcome {
    None,
    Remembered {
        item: Box<MemoryItem>,
        superseded_id: Option<String>,
        contested_with_id: Option<String>,
    },
    Forgotten {
        target: String,
        report: ForgetReport,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberOutcome {
    pub item: MemoryItem,
    pub superseded_id: Option<String>,
    pub contested_with_id: Option<String>,
    pub kept_existing: bool,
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
                "always "
                    | "never "
                    | "selalu "
                    | "jangan pernah "
                    | "i prefer "
                    | "saya lebih suka "
                    | "aku lebih suka "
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

pub struct RememberRequest<'a> {
    pub scope_uri: &'a ScopeUri,
    pub session_id: &'a str,
    pub author_id: &'a str,
    pub raw_content: &'a str,
    pub item_content: String,
    pub item_type: ItemType,
}

pub fn store_remembered_item(
    store: &MemoryStore,
    req: RememberRequest<'_>,
    rules_md_path: Option<&Path>,
) -> Result<RememberOutcome> {
    let author_id = if req.author_id.trim().is_empty() {
        "me"
    } else {
        req.author_id.trim()
    };
    let event = store.append_event(NewEvent {
        session_id: req.session_id.to_string(),
        scope_uri: req.scope_uri.clone(),
        author_id: author_id.to_string(),
        actor_role: ActorRole::User,
        content_raw: req.raw_content.trim().to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.mark_events_consolidated(std::slice::from_ref(&event.id), &now_iso8601())?;

    let item_content = store.redact_text(&req.item_content);
    let existing =
        find_supersede_candidate_item(store, req.scope_uri, req.item_type, &item_content, 50)?;
    let domain = trust_domain_key(req.scope_uri, req.item_type);
    let incoming_trust = store.get_effective_trust(author_id, &domain)?;
    let decision = match existing {
        Some(ref existing_item) => {
            let existing_trust = store.get_effective_trust(&existing_item.author_id, &domain)?;
            resolve_crt_conflict(
                existing_item,
                &IncomingClaim {
                    author_id,
                    valid_from: &event.occurred_at,
                    verification_status: VerificationStatus::UserConfirmed,
                },
                existing_trust,
                incoming_trust,
                Utc::now(),
            )
        }
        None => CrtDecision::InsertFresh,
    };

    let outcome = match decision {
        CrtDecision::KeepExisting { .. } => {
            let existing_item = existing.expect("existing item present when kept");
            RememberOutcome {
                item: existing_item,
                superseded_id: None,
                contested_with_id: None,
                kept_existing: true,
            }
        }
        CrtDecision::MarkContested { existing_id, .. } => {
            let item = store.insert_item(NewMemoryItem {
                item_type: req.item_type,
                scope_uri: req.scope_uri.clone(),
                author_id: author_id.to_string(),
                content: item_content,
                source_event_ids: vec![event.id],
                valid_from: Some(event.occurred_at),
                valid_to: None,
                supersedes_id: None,
                confidence: 1.0,
                verification_status: VerificationStatus::UserConfirmed,
            })?;
            store.mark_contested(&item.id, &existing_id, req.scope_uri)?;
            let refreshed = store.get_item(&item.id)?.unwrap_or(item);
            RememberOutcome {
                item: refreshed,
                superseded_id: None,
                contested_with_id: Some(existing_id),
                kept_existing: false,
            }
        }
        CrtDecision::SupersedeExisting { existing_id, .. } => {
            let old_sources = existing
                .as_ref()
                .map(|i| i.source_event_ids.clone())
                .unwrap_or_default();
            let item = store.insert_item(NewMemoryItem {
                item_type: req.item_type,
                scope_uri: req.scope_uri.clone(),
                author_id: author_id.to_string(),
                content: item_content,
                source_event_ids: vec![event.id],
                valid_from: Some(event.occurred_at),
                valid_to: None,
                supersedes_id: Some(existing_id.clone()),
                confidence: 1.0,
                verification_status: VerificationStatus::UserConfirmed,
            })?;
            for old_event_id in old_sources {
                let _ = store.repair_stale_descendants(&old_event_id)?;
            }
            RememberOutcome {
                item,
                superseded_id: Some(existing_id),
                contested_with_id: None,
                kept_existing: false,
            }
        }
        CrtDecision::InsertFresh => {
            let item = store.insert_item(NewMemoryItem {
                item_type: req.item_type,
                scope_uri: req.scope_uri.clone(),
                author_id: author_id.to_string(),
                content: item_content,
                source_event_ids: vec![event.id],
                valid_from: Some(event.occurred_at),
                valid_to: None,
                supersedes_id: None,
                confidence: 1.0,
                verification_status: VerificationStatus::UserConfirmed,
            })?;
            RememberOutcome {
                item,
                superseded_id: None,
                contested_with_id: None,
                kept_existing: false,
            }
        }
    };

    if let Some(path) = rules_md_path {
        sync_standing_rules_file(store, None, path)?;
    }

    Ok(outcome)
}

pub fn execute_fast_path(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    session_id: &str,
    user_input: &str,
    rules_md_path: Option<&Path>,
) -> Result<FastPathOutcome> {
    execute_fast_path_for_author(
        store,
        scope_uri,
        session_id,
        "me",
        user_input,
        rules_md_path,
    )
}

pub fn execute_fast_path_for_author(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    session_id: &str,
    author_id: &str,
    user_input: &str,
    rules_md_path: Option<&Path>,
) -> Result<FastPathOutcome> {
    match detect_directive(user_input) {
        FastPathDirective::None => Ok(FastPathOutcome::None),
        FastPathDirective::Forget { target } => {
            let report = store.forget_matching(&target, scope_uri)?;
            if let Some(path) = rules_md_path {
                sync_standing_rules_file(store, None, path)?;
            }
            Ok(FastPathOutcome::Forgotten { target, report })
        }
        FastPathDirective::Remember { content, item_type } => {
            let outcome = store_remembered_item(
                store,
                RememberRequest {
                    scope_uri,
                    session_id,
                    author_id,
                    raw_content: user_input,
                    item_content: content,
                    item_type,
                },
                rules_md_path,
            )?;

            Ok(FastPathOutcome::Remembered {
                item: Box::new(outcome.item),
                superseded_id: outcome.superseded_id,
                contested_with_id: outcome.contested_with_id,
            })
        }
    }
}

pub fn sync_standing_rules_file(
    store: &MemoryStore,
    scope_uri: Option<&ScopeUri>,
    rules_md_path: &Path,
) -> Result<()> {
    let rules = match scope_uri {
        Some(scope) => store.list_active_standing_rules(scope, 150)?,
        None => store.list_all_active_standing_rules(150)?,
    };
    write_rules_file(rules_md_path, &render_standing_rules_markdown(&rules))
}

pub fn write_rules_file(rules_md_path: &Path, markdown: &str) -> Result<()> {
    let parent = rules_md_path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(".eling-rules-{}.tmp", Uuid::new_v4().simple());
    let tmp_path = parent.join(tmp_name);
    if let Err(err) = std::fs::write(&tmp_path, markdown) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Err(err) = std::fs::rename(&tmp_path, rules_md_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}
