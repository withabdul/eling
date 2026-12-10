# Harness Integrations

Eling works across multiple AI coding agents from a single centralized binary (`~/.eling/bin/eling`) and database (`~/.eling/memory.db`). Templates are embedded directly in the `eling` binary and can be installed with one command:

```bash
eling integrations list
eling integrations install hermes            # or: antigravity, codex, cursor, opencode, all
eling integrations uninstall hermes
```

Source templates live in [`integrations/`](../integrations/) and [`plugin/`](../plugin/).

---

## 1. Integration Matrix

| Harness | Automatic Lifecycle Hooks | CLI + `eling` Skill | Static `AGENTS.md` | Legacy MCP *(Deprecated)* | Adapter / Files |
|---|---|---|---|---|---|
| **Antigravity** | `SessionStart`, `PreInvocation`, `Stop`, `PostToolUse` | `npx skills@latest add withabdul/eling` | Yes (`$PLUGIN_ROOT/rules/AGENTS.md`) | Not bundled (`eling mcp` manual fallback) | `plugin/` (default `--harness antigravity`) |
| **Codex CLI** | `SessionStart`, `UserPromptSubmit`, `PostToolUse`, `Stop` | `npx skills@latest add withabdul/eling` | Yes (`~/.eling/AGENTS.md`) | Optional (`integrations/codex/config.mcp.toml`) | `integrations/codex/hooks.json` |
| **Cursor** | `beforeSubmitPrompt`, `afterShellExecution`, `stop` | `npx skills@latest add withabdul/eling` | Optional | Optional (`integrations/cursor/mcp.json`) | `integrations/cursor/hooks.json` |
| **OpenCode** | `session.created`, `tool.execute.after`, `session.idle` | `npx skills@latest add withabdul/eling` | Yes (`~/.eling/AGENTS.md`) | Optional (`integrations/opencode/opencode.json`) | `integrations/opencode/eling-plugin.ts` |
| **Hermes Agent** | `initialize`, `prefetch`, `sync_turn`, `on_pre_compress`, `on_session_end`, `post_tool_call` | `npx skills@latest add withabdul/eling` | Yes (frozen `~/.eling/AGENTS.md` snapshot) | Not needed (optional `expose_tools` CLI fallback) | `integrations/hermes/` (`--harness hermes`) |
| **Generic MCP Client** | On-demand via legacy MCP tools | N/A | Optional (`ELING_RULES_PATH`) | Deprecated (`integrations/mcp/generic.json`) | `integrations/mcp/generic.json` |

> **CLI-first recommendation:** For coding agents with shell access, use lifecycle hooks plus the `eling` skill installed via `npx skills@latest add withabdul/eling` (source in [`skills/eling/SKILL.md`](../skills/eling/SKILL.md)). The stdio MCP server (`eling mcp`) and MCP templates under `integrations/` are **deprecated** and kept only for non-shell or legacy clients.

---

## 2. Antigravity Plugin (Native)

1. Install the centralized `eling` binary into `~/.eling/bin/` and add `~/.eling/bin` to your `PATH`.
2. Extract the release plugin archive (`eling-<target>.zip` or `.tar.gz`) into:

```text
~/.gemini/config/plugins/eling/
├── plugin.json
├── hooks.json
└── rules/
    └── AGENTS.md
```

- `hooks.json` invokes `eling hook session-start`, `eling hook pre-invocation`, `eling hook stop`, and `eling hook post-tool-use` (with a 5-second timeout and `run_command` matcher).
- Install the `eling` CLI skill separately with `npx skills@latest add withabdul/eling` so it stays managed across all your coding agents without duplicating files inside the plugin.
- When `PLUGIN_ROOT` is set by Antigravity, Eling writes standing rules automatically to `$PLUGIN_ROOT/rules/AGENTS.md`.

---

## 3. Codex CLI

Copy [`integrations/codex/hooks.json`](../integrations/codex/hooks.json) into your Codex configuration and install the skill with `npx skills@latest add withabdul/eling`. (Legacy MCP config in [`integrations/codex/config.mcp.toml`](../integrations/codex/config.mcp.toml) is deprecated and optional.)

**`hooks.json`:**

```json
{
  "hooks": {
    "SessionStart": [
      { "type": "command", "command": "eling hook --harness codex session-start" }
    ],
    "UserPromptSubmit": [
      { "type": "command", "command": "eling hook --harness codex pre-invocation" }
    ],
    "PostToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          { "type": "command", "command": "eling hook --harness codex post-tool-use" }
        ]
      }
    ],
    "Stop": [
      { "type": "command", "command": "eling hook --harness codex stop" }
    ]
  }
}
```

**`config.mcp.toml`:**

```toml
[mcp_servers.eling]
command = "eling"
args = ["mcp"]
```

On `UserPromptSubmit`, `--harness codex` emits Codex's native injection envelope:

```json
{
  "hookSpecificOutput": {
    "hookEventName": "UserPromptSubmit",
    "additionalContext": "..."
  }
}
```

---

## 4. Cursor

Copy [`integrations/cursor/hooks.json`](../integrations/cursor/hooks.json) into your Cursor configuration directory and install the skill with `npx skills@latest add withabdul/eling`. (Legacy MCP config in [`integrations/cursor/mcp.json`](../integrations/cursor/mcp.json) is deprecated and optional.)

**`hooks.json`:**

```json
{
  "version": 1,
  "hooks": {
    "beforeSubmitPrompt": [
      { "command": "eling hook --harness cursor pre-invocation" }
    ],
    "afterShellExecution": [
      { "command": "eling hook --harness cursor post-tool-use" }
    ],
    "stop": [
      { "command": "eling hook --harness cursor stop" }
    ]
  }
}
```

**`mcp.json`:**

```json
{
  "mcpServers": {
    "eling": {
      "command": "eling",
      "args": ["mcp"]
    }
  }
}
```

> Note: Cursor's `beforeSubmitPrompt` hook runs Eling's fast-path directives (`Remember:` / `Forget`) and returns `{ "continue": true }`; use the `eling` CLI (`eling recall`, `eling grep`, `eling timeline`) via the `eling` skill to pull evidence into context on demand.

---

## 5. OpenCode

OpenCode uses the thin Bun plugin ([`integrations/opencode/eling-plugin.ts`](../integrations/opencode/eling-plugin.ts)) that forwards lifecycle events to `eling hook --harness codex <event>`, paired with the `eling` CLI skill. Legacy MCP configuration (`integrations/opencode/opencode.json`) is deprecated and optional.

**`opencode.json`:**

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "eling": {
      "type": "local",
      "command": ["eling", "mcp"],
      "enabled": true
    }
  }
}
```

`eling-plugin.ts` forwards:
- `session.created` → `session-start`
- `tool.execute.after` → `post-tool-use`
- `session.idle` → `stop`

---

## 6. Hermes Agent (`MemoryProvider` Plugin)

Hermes Agent uses the zero-dependency Python `MemoryProvider` plugin in [`integrations/hermes/`](../integrations/hermes/) backed by `eling hook --harness hermes <event>`, paired with the `eling` CLI skill.

Install and activate in one command:

```bash
eling integrations install hermes
```

This writes the plugin files into `${HERMES_HOME:-$HOME/.hermes}/plugins/eling/` and sets `memory.provider: "eling"` in `~/.hermes/config.yaml` (pass `--no-config` to skip editing `config.yaml`).

Key properties:
- **Prompt-cache safe:** `system_prompt_block()` freezes `~/.eling/AGENTS.md` once at `initialize()`; `prefetch()` returns recalled context via Hermes's native sidecar path; `get_tool_schemas()` stays static (`[]` by default, or 4 CLI-backed fallback tools when `expose_tools: true`).
- **Non-blocking writes:** `sync_turn()` and `post_tool_call` run in daemon threads via `spawn_context_thread`; `on_pre_compress()` implements Checkpoint API v2 (`require_checkpoint`) and flushes turns before triggering detached `eling sleep`.

See [`integrations/hermes/README.md`](../integrations/hermes/README.md) for full configuration and setup instructions.

---

## 7. Generic MCP Client *(Deprecated)*

> **Deprecated:** `eling mcp` is deprecated in favor of the `eling` CLI + hooks + `eling` skill. Keep this template only for clients without shell access.

Any MCP-compatible client can still use [`integrations/mcp/generic.json`](../integrations/mcp/generic.json):

```json
{
  "mcpServers": {
    "eling": {
      "command": "eling",
      "args": ["mcp"],
      "env": {
        "ELING_DB_PATH": "~/.eling/memory.db",
        "ELING_RULES_PATH": "~/.eling/rules/AGENTS.md"
      }
    }
  }
}
```

---

## 8. Lifecycle Hook Mechanics (`src/hooks/`)

Every hook command reads JSON from `stdin` (stripping UTF-8 BOM if present, defaulting empty input to `{}`), resolves workspace context from `workspacePaths[0]` or `cwd`, and writes JSON to `stdout`.

### `session-start`

- Checks if `unconsolidated_token_count() > 0`.
- If so, spawns a detached one-shot `eling sleep` background process (inheriting `--db` and `--rules-md`) and returns `{}` immediately.

### `pre-invocation`

1. Sanitizes `lastUserInput` (stripping XML wrapper noise via `sanitize_transcript_content`).
2. Skips mid-turn tool-loop re-invocations (`invocationNum > 1`) so memory is injected at most once per user turn.
3. Executes **Fast-Path Directives** (`Remember:` / `Always ...` / `Forget ...` in EN + ID). If a `Forget` directive runs, returns the scrub confirmation immediately without recalling erased text.
4. Runs `HybridRetriever::recall_and_record_delta` (`limit = 6`, `raw_slot_limit = 3`, with `conversation_id` delta tracking).
5. Filters out routine tool receipts and non-admitted unverified noise, optionally applies `ELING_DECISION_PREINVOCATION_FILTER`, and renders context blocks with `include_standing_rules = false`.

### `post-tool-use`

Captures externally verified (`tool_verified`) tool outcomes with deterministic idempotency keys (`<session>:tool:<call_id>` or `<session>:tool_err:<call_id>`):

- **Tool Failures**: Any non-empty `error`, `stderr`, or non-zero `exit_code` records a `tool_error` event (`Tool failure (<tool>): <target> | error: <msg>`). Repeated failures are clustered by `SleepConsolidator` into `procedural_skill` avoidance rules.
- **Verified Shell Receipts**: For shell tools (`run_command`, `bash`, `shell`, `shell_command`, `exec_command`, `execute_command`, `terminal`) executing short commands (`<= 4` lines), Eling splits shell segments (`&&`, `||`, `;`, `|`), strips wrapper prefixes (`rtk`, `npx`, `bunx`, `uv`, `env`, `sudo`, `time`, `exec`), and records a verified receipt (`Verified command succeeded: ...`) when a segment runs a verification tool:
  - Rust: `cargo test|clippy|check|build`, `cargo fmt --check`, `rustfmt --check`, `clippy-driver`, `cargo-clippy`
  - JS/TS: `bun|npm|pnpm|yarn [run] test|tests|build|lint|typecheck|check`, `jest`, `vitest`, `tsc`, `eslint`
  - Python: `pytest`, `ruff`, `mypy`, `python|python3 -m pytest|unittest|mypy|ruff`
  - Go: `go test|build|vet`

### `stop`

1. Ignores non-final stops (`terminationReason != "NO_TOOL_CALL"`).
2. Reads incremental transcript deltas from `transcriptPath` starting at the byte offset stored in `transcript_cursors`, sanitizing XML wrappers and appending turns to `L0`.
3. Falls back to appending `lastUserInput` with an idempotency key (`<session>:stop:<sha256>`) if no transcript delta was ingested.
4. If `unconsolidated_token_count() >= ELING_SLEEP_WATERMARK_TOKENS` (default `15,000`), spawns a detached one-shot `eling sleep` worker.

---

## 9. Building a Custom Harness Adapter

If your coding agent supports shell hooks, pipe a JSON payload into `eling hook --harness codex <event>`. The `codex` normalizer (`src/hooks/adapter.rs`) accepts flexible field aliases:

| Logical Field | Accepted JSON Keys |
|---|---|
| Conversation / Session ID | `conversation_id`, `conversationId`, `session_id`, `sessionId`, `generation_id` |
| Workspace Paths | `workspacePaths`, `workspace_paths`, `workspace_roots` |
| Working Directory | `cwd`, `working_directory`, `workingDirectory` |
| Transcript JSONL Path | `transcriptPath`, `transcript_path` |
| User Prompt | `lastUserInput`, `last_user_input`, `prompt`, `user_prompt`, `input` |
| Tool Name / Args / Error | `toolCall.{id,name,args}`, `tool_name`/`toolName`, `tool_use_id`/`call_id`, `tool_input`/`toolInput`, `command`/`cmd`, `error`/`stderr`/`exit_code`/`tool_response` |
