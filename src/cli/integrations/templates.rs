pub(super) const HERMES_INIT_PY: &str = include_str!("../../../integrations/hermes/__init__.py");
pub(super) const HERMES_CONFIG_PY: &str = include_str!("../../../integrations/hermes/config.py");
pub(super) const HERMES_RUNNER_PY: &str = include_str!("../../../integrations/hermes/runner.py");
pub(super) const HERMES_PLUGIN_YAML: &str =
    include_str!("../../../integrations/hermes/plugin.yaml");
pub(super) const HERMES_README_MD: &str = include_str!("../../../integrations/hermes/README.md");

pub(super) const CODEX_HOOKS_JSON: &str = include_str!("../../../integrations/codex/hooks.json");
pub(super) const CURSOR_HOOKS_JSON: &str = include_str!("../../../integrations/cursor/hooks.json");
pub(super) const OPENCODE_PLUGIN_TS: &str =
    include_str!("../../../integrations/opencode/eling-plugin.ts");

pub(super) const ANTIGRAVITY_PLUGIN_JSON: &str = include_str!("../../../plugin/plugin.json");
pub(super) const ANTIGRAVITY_RULES_MD: &str = include_str!("../../../plugin/rules/AGENTS.md");

#[cfg(windows)]
pub(super) const ANTIGRAVITY_HOOKS_JSON: &str = include_str!("../../../plugin/hooks.windows.json");

#[cfg(not(windows))]
pub(super) const ANTIGRAVITY_HOOKS_JSON: &str = include_str!("../../../plugin/hooks.unix.json");

pub(super) fn hermes_plugin_files() -> &'static [(&'static str, &'static str)] {
    &[
        ("__init__.py", HERMES_INIT_PY),
        ("config.py", HERMES_CONFIG_PY),
        ("runner.py", HERMES_RUNNER_PY),
        ("plugin.yaml", HERMES_PLUGIN_YAML),
        ("README.md", HERMES_README_MD),
    ]
}
