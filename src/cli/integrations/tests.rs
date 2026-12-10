use std::fs;

use tempfile::tempdir;

use super::actions::{install_harness, uninstall_harness};
use super::hermes_yaml::{remove_memory_provider_yaml, set_memory_provider_yaml, YamlConfigUpdate};
use super::paths::{inspect_harness, HarnessKind, InstallRoots};

fn test_roots() -> (tempfile::TempDir, InstallRoots) {
    let dir = tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let roots = InstallRoots {
        hermes_home: home.join(".hermes"),
        xdg_config_home: home.join(".config"),
        home_dir: home,
    };
    (dir, roots)
}

#[test]
fn hermes_yaml_updates_and_removes_provider_cleanly() {
    let raw = "model: gpt-5\nmemory:\n  memory_enabled: false\n  provider: \"mem0\"\nother: 1\n";
    let (updated, status) = set_memory_provider_yaml(raw, "eling");
    assert_eq!(status, YamlConfigUpdate::Updated);
    assert!(updated.contains("provider: \"eling\""));
    assert!(updated.contains("memory_enabled: false"));
    assert!(updated.contains("other: 1"));

    let (_, unchanged) = set_memory_provider_yaml(&updated, "eling");
    assert_eq!(unchanged, YamlConfigUpdate::Unchanged);

    let (removed, rm_status) = remove_memory_provider_yaml(&updated, "eling");
    assert_eq!(rm_status, YamlConfigUpdate::Removed);
    assert!(!removed.contains("provider: \"eling\""));
    assert!(removed.contains("memory_enabled: false"));
}

#[test]
fn hermes_yaml_appends_section_when_missing_and_cleans_empty_block() {
    let raw = "model: deepseek\n";
    let (updated, status) = set_memory_provider_yaml(raw, "eling");
    assert_eq!(status, YamlConfigUpdate::Updated);
    assert!(updated.contains("memory:\n  provider: \"eling\""));

    let (removed, rm_status) = remove_memory_provider_yaml(&updated, "eling");
    assert_eq!(rm_status, YamlConfigUpdate::Removed);
    assert!(removed.contains("memory: {}"));
}

#[test]
fn install_and_uninstall_hermes_manages_files_and_config() {
    let (_dir, roots) = test_roots();

    let res = install_harness(&roots, HarnessKind::Hermes, false, false).expect("install hermes");
    assert_eq!(res.status, "installed");
    let plugin_dir = roots.target_path(HarnessKind::Hermes);
    assert!(plugin_dir.join("__init__.py").is_file());
    assert!(plugin_dir.join("config.py").is_file());
    assert!(plugin_dir.join("runner.py").is_file());
    assert!(plugin_dir.join("plugin.yaml").is_file());
    assert!(plugin_dir.join("README.md").is_file());

    let cfg = fs::read_to_string(roots.hermes_home.join("config.yaml")).expect("read config");
    assert!(cfg.contains("provider: \"eling\""));

    let status = inspect_harness(&roots, HarnessKind::Hermes);
    assert!(status.installed);

    let rm = uninstall_harness(&roots, HarnessKind::Hermes, false).expect("uninstall hermes");
    assert_eq!(rm.status, "removed");
    assert!(!plugin_dir.exists());
    let cfg_after = fs::read_to_string(roots.hermes_home.join("config.yaml")).expect("read config");
    assert!(!cfg_after.contains("provider: \"eling\""));
}

#[test]
fn install_codex_respects_existing_hooks_unless_forced() {
    let (_dir, roots) = test_roots();
    let hooks_path = roots.target_path(HarnessKind::Codex);
    fs::create_dir_all(hooks_path.parent().expect("parent")).expect("mkdir");
    fs::write(&hooks_path, "{\"hooks\":{\"Stop\":[]}}").expect("seed hooks");

    let res = install_harness(&roots, HarnessKind::Codex, false, false).expect("install sidecar");
    assert_eq!(res.status, "sidecar_written");
    assert!(hooks_path.with_file_name("hooks.eling.json").is_file());

    let forced = install_harness(&roots, HarnessKind::Codex, true, false).expect("force install");
    assert_eq!(forced.status, "installed");
    let written = fs::read_to_string(&hooks_path).expect("read hooks");
    assert!(written.contains("eling hook --harness codex"));
}

#[test]
fn install_and_uninstall_antigravity_and_opencode() {
    let (_dir, roots) = test_roots();

    let ag = install_harness(&roots, HarnessKind::Antigravity, false, false).expect("install ag");
    assert_eq!(ag.status, "installed");
    let ag_dir = roots.target_path(HarnessKind::Antigravity);
    assert!(ag_dir.join("plugin.json").is_file());
    assert!(ag_dir.join("hooks.json").is_file());
    assert!(ag_dir.join("rules").join("AGENTS.md").is_file());

    let rm_ag = uninstall_harness(&roots, HarnessKind::Antigravity, false).expect("uninstall ag");
    assert_eq!(rm_ag.status, "removed");
    assert!(!ag_dir.join("plugin.json").is_file());
    assert!(ag_dir.join("rules").join("AGENTS.md").is_file());

    let oc = install_harness(&roots, HarnessKind::Opencode, false, false).expect("install oc");
    assert_eq!(oc.status, "installed");
    assert!(roots.target_path(HarnessKind::Opencode).is_file());

    let rm_oc = uninstall_harness(&roots, HarnessKind::Opencode, false).expect("uninstall oc");
    assert_eq!(rm_oc.status, "removed");
    assert!(!roots.target_path(HarnessKind::Opencode).is_file());
}
