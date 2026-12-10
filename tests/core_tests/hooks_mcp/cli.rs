use serde_json::{json, Value};
use std::io::Write;
use tempfile::tempdir;

use eling::core::error::Result;

#[test]
fn cli_remember_stores_curated_item_and_mcp_emits_deprecation_warning() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let bin = env!("CARGO_BIN_EXE_eling");

    let remember_json_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:cli-test",
            "--author",
            "abdul",
            "remember",
            "--item-type",
            "standing_rule",
            "--json",
            "Always use bun runtime",
        ])
        .output()?;
    assert!(
        remember_json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remember_json_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&remember_json_out.stdout)?;
    assert_eq!(parsed["item"]["item_type"], json!("standing_rule"));
    assert_eq!(
        parsed["item"]["verification_status"],
        json!("user_confirmed")
    );
    assert_eq!(parsed["item"]["content"], json!("Always use bun runtime"));
    assert_eq!(parsed["kept_existing"], json!(false));

    let rules_md = std::fs::read_to_string(&rules_path)?;
    assert!(rules_md.contains("Always use bun runtime"));

    let remember_text_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:cli-test",
            "remember",
            "--item-type",
            "semantic_fact",
            "Primary database is SQLite",
        ])
        .output()?;
    assert!(remember_text_out.status.success());
    let stdout_text = String::from_utf8_lossy(&remember_text_out.stdout);
    assert!(stdout_text.contains("Stored semantic_fact"));
    assert!(stdout_text.contains("Primary database is SQLite"));

    let mcp_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "mcp",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(mcp_out.status.success());
    assert!(mcp_out.stdout.is_empty());
    let mcp_stderr = String::from_utf8_lossy(&mcp_out.stderr);
    assert!(mcp_stderr.contains("deprecated"));
    Ok(())
}

#[test]
fn cli_global_flags_stdin_all_projects_and_status_work() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let bin = env!("CARGO_BIN_EXE_eling");

    let mut remember_stdin = std::process::Command::new(bin)
        .args([
            "remember",
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--author",
            "abdul",
            "--item-type",
            "standing_rule",
            "--stdin",
            "--json",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    remember_stdin
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Use $BUN_HOME and single quotes safely\n")?;
    let remember_out = remember_stdin.wait_with_output()?;
    assert!(
        remember_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remember_out.stderr)
    );
    let remember_json: Value = serde_json::from_slice(&remember_out.stdout)?;
    assert_eq!(
        remember_json["item"]["content"],
        json!("Use $BUN_HOME and single quotes safely")
    );

    let mut ingest_dash = std::process::Command::new(bin)
        .args([
            "ingest",
            "--db",
            db_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:beta",
            "--verified",
            "-",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    ingest_dash
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Cross-project sentinel token: E_ALPHA_BETA_42")?;
    let ingest_out = ingest_dash.wait_with_output()?;
    assert!(
        ingest_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ingest_out.stderr)
    );

    let grep_all = std::process::Command::new(bin)
        .args([
            "grep",
            "--db",
            db_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--all-projects",
            "--json",
            "E_ALPHA_BETA_42",
        ])
        .output()?;
    assert!(grep_all.status.success());
    let grep_events: Vec<Value> = serde_json::from_slice(&grep_all.stdout)?;
    assert_eq!(grep_events.len(), 1);
    assert_eq!(
        grep_events[0]["scope_uri"],
        json!("space:personal/proj:beta")
    );

    let status_out = std::process::Command::new(bin)
        .args([
            "status",
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--all-projects",
            "--json",
        ])
        .output()?;
    assert!(status_out.status.success());
    let status_json: Value = serde_json::from_slice(&status_out.stdout)?;
    assert_eq!(status_json["rules_md_exists"], json!(true));
    assert_eq!(status_json["database"]["scopes_total"], json!(2));
    assert_eq!(status_json["database"]["events_total"], json!(2));
    assert_eq!(status_json["database"]["items_standing_rules"], json!(1));
    assert_eq!(status_json["active_scopes"]["events_total"], json!(2));
    Ok(())
}
