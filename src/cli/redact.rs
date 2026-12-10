use std::path::Path;

use eling::core::config::ResolvedContext;
use eling::core::error::Result;
use eling::core::fast_path::sync_standing_rules_file;
use eling::store::MemoryStore;

use super::resolve_read_scopes;

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_redact(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    rules_md_path: Option<&Path>,
    apply: bool,
    all_scopes: bool,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
    json: bool,
) -> Result<()> {
    let scopes = if all_scopes {
        None
    } else {
        Some(resolve_read_scopes(
            resolved,
            no_merge,
            all_projects,
            read_scopes,
        )?)
    };

    let mut cfg = store.redaction_config().clone();
    cfg.enabled = true;

    let mut report = store.redact_existing(scopes.as_deref(), apply, &cfg)?;
    if apply && report.redacted_items > 0 {
        if let Some(path) = rules_md_path {
            sync_standing_rules_file(store, None, path)?;
            report.rules_synced = true;
        }
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let mode = if report.dry_run { "DRY-RUN" } else { "APPLIED" };
    println!(
        "[{mode}] Scanned {} events and {} items across {}.",
        report.scanned_events,
        report.scanned_items,
        report.scopes.join(", ")
    );
    println!(
        "Matches: {} events, {} items ({} replacements total).",
        report.redacted_events, report.redacted_items, report.total_replacements
    );
    if !report.counts_by_kind.is_empty() {
        let breakdown: Vec<String> = report
            .counts_by_kind
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("By kind: {}", breakdown.join(", "));
    }
    if report.dry_run && report.total_replacements > 0 {
        println!("Re-run with --apply to scrub matched records in place.");
    } else if !report.dry_run {
        println!(
            "Cleared stale vectors: {}, AGENTS.md synced: {}.",
            report.cleared_vectors, report.rules_synced
        );
    }
    Ok(())
}
