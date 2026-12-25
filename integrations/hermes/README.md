# Eling MemoryProvider Plugin for Hermes Agent

Zero-dependency Python `MemoryProvider` plugin that connects [Hermes Agent](https://github.com/nousresearch/hermes-agent) to the centralized local `eling` binary (`~/.eling/bin/eling`) and `~/.eling/memory.db` store—sharing memory seamlessly across Antigravity, Codex, Cursor, OpenCode, and Hermes.

## Prerequisites

1. Install the `eling` binary (e.g., via `install.sh` / `install.ps1` or `cargo install --path .`).
2. Pair with the [`eling` skill](../../skills/eling/SKILL.md) so Hermes can invoke `eling recall`, `eling grep`, `eling remember`, and `eling forget` on demand via shell progressive disclosure.

## Install

Run one command from the `eling` CLI (no repo clone or manual file copy required):

```bash
eling integrations install hermes
```

This writes the embedded plugin files into `${HERMES_HOME:-$HOME/.hermes}/plugins/eling/` and sets `memory.provider: "eling"` in `${HERMES_HOME:-$HOME/.hermes}/config.yaml`.

Useful options:

```bash
eling integrations list                     # inspect installed status across all harnesses
eling integrations install hermes --no-config # install plugin files without touching config.yaml
eling integrations uninstall hermes         # remove plugin and unset memory.provider
```

Optional interactive configuration via `hermes memory setup` writes `~/.hermes/eling.json`. To disable Hermes's built-in `MEMORY.md` writes when using `eling` exclusively, add `memory_enabled: false` under `memory:` in `~/.hermes/config.yaml`.

<details>
<summary>Manual install (without CLI helper)</summary>

```bash
# macOS / Linux
mkdir -p "${HERMES_HOME:-$HOME/.hermes}/plugins/eling"
cp integrations/hermes/*.py integrations/hermes/plugin.yaml integrations/hermes/README.md \
  "${HERMES_HOME:-$HOME/.hermes}/plugins/eling/"
```

```powershell
# Windows PowerShell
$hermesHome = if ($env:HERMES_HOME) { $env:HERMES_HOME } else { Join-Path $HOME ".hermes" }
$dest = Join-Path $hermesHome "plugins\eling"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item integrations\hermes\*.py, integrations\hermes\plugin.yaml, integrations\hermes\README.md $dest
```

Then enable `memory.provider: "eling"` in `~/.hermes/config.yaml`:

```yaml
memory:
  provider: "eling"
```

</details>

## Lifecycle Mapping

| Hermes Hook | `eling` Operation | Notes |
|---|---|---|
| `initialize(session_id)` | Freezes `~/.eling/AGENTS.md` + `eling hook --harness hermes session-start` | Spawns detached sleep if unconsolidated backlog exists |
| `system_prompt_block()` | Returns frozen session-start `AGENTS.md` snapshot | Byte-identical for the entire session (prompt-cache safe) |
| `prefetch(query)` | `eling hook --harness hermes pre-invocation` | EN/ID fast-path directives + 3-path hybrid recall + delta tracking |
| `sync_turn(user, assistant)` | `eling hook --harness hermes stop` (daemon thread via `spawn_context_thread`) | Non-blocking verbatim L0 SQLite append (`<5 ms`, `$0` LLM) |
| `on_pre_compress(messages)` | Flushes turns + `eling hook --harness hermes stop` (`force_sleep: true`) | Checkpoint API v2 (`require_checkpoint` fail-closed) |
| `on_session_switch(new_session_id)` | Rebinds later writes to the new session | Waits for the pending turn sync first |
| `on_session_end(messages)` | Flushes turns + detached one-shot `eling sleep` | Consolidates session backlog |
| `on_memory_write(...)` | Optional mirror to `eling remember` / `eling forget` | Off by default (`mirror_memory_writes: false`) |
| `post_tool_call` (observer) | `eling hook --harness hermes post-tool-use` | Captures verified shell receipts and tool failures |

## Shared Server Mode

Set `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` in the environment of the Hermes process to send hooks and tools to a shared [`eling serve`](https://github.com/withabdul/eling/blob/main/docs/server.md) instance. The plugin itself does not change. On a new client, run `eling rules-sync` in the project folder before you start Hermes, because the plugin reads the local rules file one time at the start of the session. When the server is not reachable, `on_pre_compress(require_checkpoint=True)` raises an error instead of losing the checkpoint.

## Prompt-Cache Safety

- `system_prompt_block()` is snapshotted once in `initialize()` and never re-reads disk or injects dynamic timestamps mid-session.
- Recalled memory is returned exclusively through Hermes's native `prefetch()` sidecar path on the latest user turn.
- `get_tool_schemas()` stays static for the entire session (`[]` by default when shell access + `eling` skill is used).

## Configuration Options

Stored in `$HERMES_HOME/eling.json` (via `hermes memory setup`) or overridden via environment variables:

| Key (`eling.json`) | Env Var Override | Default | Description |
|---|---|---|---|
| `eling_bin` | `ELING_BIN` | auto (`PATH` / `~/.eling/bin/eling`) | Path to `eling` executable |
| `space` | `ELING_SPACE` | auto | Space override |
| `author` | `ELING_AUTHOR` | auto | Provenance author override |
| `rules_md_path` | `ELING_RULES_PATH` | `~/.eling/AGENTS.md` | Standing rules snapshot file |
| `expose_tools` | `ELING_HERMES_EXPOSE_TOOLS` | `false` | Expose fallback `eling_recall`, `eling_grep`, `eling_remember`, `eling_forget` tools for non-shell environments |
| `mirror_memory_writes` | `ELING_HERMES_MIRROR_MEMORY_WRITES` | `false` | Mirror Hermes built-in `MEMORY.md` writes into `eling` |
| `capture_tool_hooks` | `ELING_HERMES_CAPTURE_TOOLS` | `true` | Forward `post_tool_call` events to `eling` |
