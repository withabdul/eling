use clap::{Subcommand, ValueEnum};
use std::path::Path;

use eling::core::config::ResolvedContext;
use eling::core::domain::{ItemType, VerificationStatus};
use eling::core::error::{ElingError, Result};
use eling::core::fast_path::sync_standing_rules_file;
use eling::store::{MemoryStore, ReviewFilter, ReviewListMode};

use super::resolve_read_scopes;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReviewStatusArg {
    Review,
    Unverified,
    Contested,
    Active,
    All,
}

impl From<ReviewStatusArg> for ReviewListMode {
    fn from(value: ReviewStatusArg) -> Self {
        match value {
            ReviewStatusArg::Review => Self::Review,
            ReviewStatusArg::Unverified => Self::Unverified,
            ReviewStatusArg::Contested => Self::Contested,
            ReviewStatusArg::Active => Self::Active,
            ReviewStatusArg::All => Self::All,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum ReviewCommands {
    List {
        #[arg(long, value_enum, default_value_t = ReviewStatusArg::Review)]
        status: ReviewStatusArg,
        #[arg(long)]
        item_type: Option<String>,
        #[arg(long)]
        author_filter: Option<String>,
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    Inspect {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Approve {
        id: String,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        item_type: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Edit {
        id: String,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        item_type: Option<String>,
        #[arg(long)]
        verified: Option<bool>,
        #[arg(long)]
        json: bool,
    },
    Reject {
        id: String,
        #[arg(long)]
        purge: bool,
        #[arg(long)]
        json: bool,
    },
    Resolve {
        winner_id: String,
        #[arg(long = "loser")]
        losers: Vec<String>,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

pub fn handle_review_command(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    rules_md_path: Option<&Path>,
    action: ReviewCommands,
) -> Result<()> {
    match action {
        ReviewCommands::List {
            status,
            item_type,
            author_filter,
            no_merge,
            all_projects,
            read_scopes,
            limit,
            json,
        } => {
            let scopes = resolve_read_scopes(resolved, no_merge, all_projects, &read_scopes)?;
            let parsed_type = parse_optional_item_type(item_type.as_deref())?;
            let items = store.list_review_items_multi(
                &scopes,
                &ReviewFilter {
                    mode: status.into(),
                    item_type: parsed_type,
                    author_id: author_filter,
                },
                limit,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else if items.is_empty() {
                println!("No items matching review filter.");
            } else {
                println!("[MEMORY REVIEW QUEUE ({})]", items.len());
                for item in items {
                    println!(
                        "- [{} | {} | {} | {} | {} | {}] {}",
                        item.id,
                        item.status.as_str(),
                        item.verification_status.as_str(),
                        item.item_type.as_str(),
                        item.author_id,
                        item.scope_uri.as_str(),
                        item.content.replace('\n', " ")
                    );
                }
            }
        }
        ReviewCommands::Inspect { id, json } => {
            let inspection = store
                .inspect_item(&id)?
                .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {id}")))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&inspection)?);
            } else {
                let item = &inspection.item;
                println!("Item: {}", item.id);
                println!(
                    "Type: {} | Status: {} | Verification: {} | Confidence: {:.2}",
                    item.item_type.as_str(),
                    item.status.as_str(),
                    item.verification_status.as_str(),
                    item.confidence
                );
                println!(
                    "Scope: {} | Author: {} | ValidFrom: {}",
                    item.scope_uri.as_str(),
                    item.author_id,
                    item.valid_from
                );
                println!("Content: {}", item.content);
                if !inspection.conflicting_items.is_empty() {
                    println!("Conflicts:");
                    for other in &inspection.conflicting_items {
                        println!(
                            "  - [{} | {} | {}] {}",
                            other.id,
                            other.author_id,
                            other.verification_status.as_str(),
                            other.content.replace('\n', " ")
                        );
                    }
                }
                if !inspection.source_events.is_empty() {
                    println!("Source Events:");
                    for evt in &inspection.source_events {
                        println!(
                            "  - [{} | {} | {}] {}",
                            evt.id,
                            evt.occurred_at,
                            evt.author_id,
                            evt.content_raw.replace('\n', " ")
                        );
                    }
                }
            }
        }
        ReviewCommands::Approve {
            id,
            content,
            item_type,
            json,
        } => {
            let parsed_type = parse_optional_item_type(item_type.as_deref())?;
            let updated = store.approve_item(&id, content.as_deref(), parsed_type)?;
            sync_rules(store, rules_md_path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                println!(
                    "Approved {} [type={}, status={}, verification={}]: {}",
                    updated.id,
                    updated.item_type.as_str(),
                    updated.status.as_str(),
                    updated.verification_status.as_str(),
                    updated.content
                );
            }
        }
        ReviewCommands::Edit {
            id,
            content,
            item_type,
            verified,
            json,
        } => {
            let parsed_type = parse_optional_item_type(item_type.as_deref())?;
            let verification = verified.map(|v| {
                if v {
                    VerificationStatus::UserConfirmed
                } else {
                    VerificationStatus::Unverified
                }
            });
            let updated = store.edit_item(&id, content.as_deref(), parsed_type, verification)?;
            sync_rules(store, rules_md_path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                println!(
                    "Updated {} [type={}, verification={}]: {}",
                    updated.id,
                    updated.item_type.as_str(),
                    updated.verification_status.as_str(),
                    updated.content
                );
            }
        }
        ReviewCommands::Reject { id, purge, json } => {
            let outcome = store.reject_item(&id, purge)?;
            sync_rules(store, rules_md_path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else if outcome.purged {
                println!("Purged item {}", outcome.item_id);
            } else {
                println!("Rejected item {} (status=deleted)", outcome.item_id);
            }
        }
        ReviewCommands::Resolve {
            winner_id,
            losers,
            content,
            json,
        } => {
            let report = store.resolve_conflict(&winner_id, &losers, content.as_deref())?;
            sync_rules(store, rules_md_path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Resolved conflict: winner={} superseded={:?}",
                    report.winner.id, report.superseded_ids
                );
            }
        }
    }
    Ok(())
}

fn parse_optional_item_type(raw: Option<&str>) -> Result<Option<ItemType>> {
    match raw {
        Some(value) if !value.trim().is_empty() => ItemType::parse(value.trim())
            .map(Some)
            .ok_or_else(|| ElingError::InvalidInput(format!("unsupported item_type '{value}'"))),
        _ => Ok(None),
    }
}

fn sync_rules(store: &MemoryStore, rules_md_path: Option<&Path>) -> Result<()> {
    if let Some(path) = rules_md_path {
        sync_standing_rules_file(store, None, path)?;
    }
    Ok(())
}
