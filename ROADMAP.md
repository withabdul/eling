# Eling Roadmap

Planned work prioritized by impact. Completed core phases and architecture decisions live in [`docs/PLAN.md`](docs/PLAN.md).

---

## 1. Cross-Platform Setup Scripts (`install.sh` & `install.ps1`) — Completed

One-command installation, upgrade, and uninstall scripts for macOS/Linux ([`install.sh`](install.sh)) and Windows PowerShell ([`install.ps1`](install.ps1)):

- Downloads the latest (or pinned `--version` / `-Version`) release binary into `~/.eling/bin/` (`%USERPROFILE%\.eling\bin\`) and adds it to `PATH`.
- Optionally wires harness integrations (`--harness antigravity,codex,cursor,opencode|all`), installs the `eling` skill (`--with-skill` -> `npx skills@latest add withabdul/eling`), and configures local EmbeddingGemma 2 (`--embed ollama` or `--embed llama-server`).
- Idempotent re-runs for upgrades and `--uninstall` / `-Uninstall` without overwriting or deleting `~/.eling/memory.db`, `~/.eling/config.json`, or `AGENTS.md`.
- Verified via syntax checks, `shellcheck`, and offline end-to-end smoke tests in [`.github/workflows/ci.yml`](.github/workflows/ci.yml).

---

## 2. Hermes Agent Integration (`MemoryProvider` Plugin + `eling` Skill) — Planned

Native integration for Nous Research's **Hermes Agent** using its `MemoryProvider` plugin slot paired with the existing [`skills/eling/SKILL.md`](skills/eling/SKILL.md) skill.

### Architecture
- **Thin zero-dependency Python wrapper** (`~/.hermes/plugins/memory/eling/`, stdlib `subprocess` + `json` only) delegating to the centralized `~/.eling/bin/eling` binary and `~/.eling/memory.db` store (shared across Antigravity, Codex, Cursor, OpenCode, and Hermes).
- **Lifecycle mapping:**
  - `initialize(session_id, **kwargs)` -> capture frozen standing-rules snapshot (`AGENTS.md`) and trigger `eling hook --harness hermes session-start` (detached sleep if unconsolidated backlog exists).
  - `system_prompt_block()` -> return the frozen session-start standing-rules snapshot (never re-read disk mid-session).
  - `prefetch(query, session_id=...)` -> run `eling hook --harness hermes pre-invocation` (EN/ID fast-path directives + 3-path hybrid recall + delta tracking).
  - `sync_turn(user, assistant, session_id=...)` -> zero-LLM verbatim L0 append (`<5 ms`).
  - `on_pre_compress()` & `on_session_end()` -> flush turns and trigger detached one-shot `eling sleep`.
  - `on_memory_write()` -> optional mirror from built-in `MEMORY.md` to `eling` (or disable `memory_enabled` when using `eling` exclusively).
  - `get_tool_schemas()` -> empty `[]` by default when shell access is available (rely on CLI + `eling` skill via progressive disclosure); optional fallback tools (`recall`, `grep`, `remember`, `forget`) for non-shell environments without reviving deprecated `eling mcp`.
- **Optional observer hook (`post_tool_call`):** forward tool outcomes to `eling hook --harness hermes post-tool-use` to enable verified shell receipts and tool-failure clustering (`procedural_skill`).
- **Rust adapter:** add `--harness hermes` normalization in `src/hooks/adapter.rs` (or reuse `codex` schema where identical).

### Prompt-Cache Safety Rules
- Keep `system_prompt_block()` **byte-identical** for the entire session (frozen snapshot at `initialize()`, no dynamic timestamps or mid-session disk reloads).
- Rely on Hermes's native `prefetch()` injection path (sidecar `<memory-context>` on the latest user turn only, never mutating system prompt or earlier turns).
- Never mutate `system` prompt or prior messages via `pre_llm_call`.
- Keep `get_tool_schemas()` static across the session (or empty `[]` when using CLI + skill).

### Open Decisions Before Implementation
- Distribution format: template folder under `integrations/hermes/` vs. standalone Python package with `hermes_agent.memory_providers` entry point (or both).
- Dedicated `--harness hermes` adapter in `src/hooks/adapter.rs` vs. reusing `--harness codex`.

---

## 3. Centralized Server Mode — Later

- Multi-user shared space sync server mode built on top of the local centralized `~/.eling/memory.db` schema (see [`docs/PLAN.md`](docs/PLAN.md)).
