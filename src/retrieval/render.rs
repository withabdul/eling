use crate::core::domain::{MemoryItem, RecallResult, ScopeUri};
use crate::retrieval::focus::{focus_recall_result_for_render, ContextFocusConfig};

const STANDING_RULES_MAX_BYTES: usize = 20_000;
const STANDING_RULES_MAX_LINES: usize = 180;

pub fn render_focused_context_blocks(
    query_text: &str,
    result: &RecallResult,
    include_standing_rules: bool,
    focus: ContextFocusConfig,
) -> String {
    if !focus.enabled {
        return render_context_blocks(result, include_standing_rules);
    }
    let focused = focus_recall_result_for_render(query_text, result, include_standing_rules, focus);
    render_context_blocks(&focused, include_standing_rules)
}

pub fn render_context_blocks(result: &RecallResult, include_standing_rules: bool) -> String {
    let mut sections: Vec<String> = Vec::new();

    if include_standing_rules && !result.standing_rules.is_empty() {
        let mut block = String::from("[STANDING RULES & ACTIVE PREFERENCES]\n");
        for rule in &result.standing_rules {
            block.push_str(&format!(
                "- [{} | {} | {} | {}] {}\n",
                rule.item_type.as_str(),
                rule.valid_from,
                rule.author_id,
                format_space_label(&rule.scope_uri),
                rule.content.trim()
            ));
        }
        sections.push(block.trim_end().to_string());
    }

    if !result.raw_evidence.is_empty() || !result.distilled_notes.is_empty() {
        let mut block = String::from("[RETRIEVED EVIDENCE — CHRONOLOGICAL]\n");
        for raw in &result.raw_evidence {
            let author = raw.author_id.as_deref().unwrap_or("unknown");
            let space_part = format_opt_space_label(raw.scope_uri.as_ref());
            block.push_str(&format!(
                "- [RAW | {} | {}{} | {}] {}\n",
                raw.occurred_at,
                author,
                space_part,
                raw.verification_status.as_str(),
                raw.content.trim()
            ));
        }
        for note in &result.distilled_notes {
            let label = note.item_type.map(|t| t.as_str()).unwrap_or("note");
            let author = note.author_id.as_deref().unwrap_or("me");
            let space_part = format_opt_space_label(note.scope_uri.as_ref());
            block.push_str(&format!(
                "- [ITEM | {} | {} | {}{} | {}] {}\n",
                label,
                note.occurred_at,
                author,
                space_part,
                note.verification_status.as_str(),
                note.content.trim()
            ));
        }
        sections.push(block.trim_end().to_string());
    }

    if !result.contested_items.is_empty() {
        let mut block = String::from("[CONTESTED CLAIMS — VERIFY PROVENANCE]\n");
        for item in &result.contested_items {
            let author = item.author_id.as_deref().unwrap_or("me");
            let space_part = format_opt_space_label(item.scope_uri.as_ref());
            block.push_str(&format!(
                "- [CONTESTED | {} | {}{} | {}] {}\n",
                item.occurred_at,
                author,
                space_part,
                item.verification_status.as_str(),
                item.content.trim()
            ));
        }
        sections.push(block.trim_end().to_string());
    }

    if !result.recent_turns.is_empty() {
        let mut block = String::from("[RECENT RAW TURNS]\n");
        for evt in &result.recent_turns {
            block.push_str(&format!(
                "- [RECENT | {} | {} | {}] {}\n",
                evt.occurred_at,
                evt.author_id,
                format_space_label(&evt.scope_uri),
                evt.content_raw.trim()
            ));
        }
        sections.push(block.trim_end().to_string());
    }

    if sections.is_empty() {
        return String::new();
    }

    sections.push(
        "[VERIFICATION & ABSTENTION GUARDRAIL]\n\
         - Prefer the latest ISO-8601 timestamp and active non-superseded facts.\n\
         - If claims are marked CONTESTED, surface both viewpoints with their provenance.\n\
         - Ground answers in the retrieved evidence (including clear conversational context); if the requested fact is absent or contradicts the evidence, state that it is not in memory."
            .to_string(),
    );

    sections.join("\n\n")
}

pub fn render_standing_rules_markdown(rules: &[MemoryItem]) -> String {
    let header = "# Eling Standing Rules\n\n\
                  Auto-generated active user rules and preferences. Follow these rules unless overridden by a newer explicit directive.\n\n";
    let mut output = String::from(header);

    for (line_count, rule) in (header.lines().count()..).zip(rules.iter()) {
        let cleaned = rule.content.replace(['\r', '\n'], " ");
        let entry = format!(
            "- [{} | {} | {} | {}] {}\n",
            rule.item_type.as_str(),
            rule.valid_from,
            rule.author_id,
            rule.scope_uri.as_str(),
            cleaned.trim()
        );
        if line_count + 1 > STANDING_RULES_MAX_LINES {
            break;
        }
        if output.len() + entry.len() > STANDING_RULES_MAX_BYTES {
            break;
        }
        output.push_str(&entry);
    }

    output
}

fn format_space_label(scope_uri: &ScopeUri) -> String {
    match scope_uri.space_name() {
        Some(space) => format!("space:{space}"),
        None => scope_uri.as_str().to_string(),
    }
}

fn format_opt_space_label(scope_uri: Option<&ScopeUri>) -> String {
    match scope_uri {
        Some(scope) => format!(" | {}", format_space_label(scope)),
        None => String::new(),
    }
}
