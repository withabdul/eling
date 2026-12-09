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

## 3. Dialogue-Aware Focused Context Packing (Zero-LLM Token Reduction) — Planned

Reduce read-time prompt context from ~28K tokens/query to **~6.1K–7.0K tokens/query (-75% to -78%)** while preserving `eling`'s `$0` write-time LLM architecture and verbatim L0 ledger.

### Motivation & Offline Simulation Findings (LongMemEval-S, N=500)
- In top-10 retrieved LongMemEval-S sessions (~130K chars / ~28.1K prompt tokens), **88.5%** (`113K chars`) consists of verbose `Assistant:` turns, while all `User:` turns across all 10 sessions total only **11.5%** (`14.7K chars` / ~3.2K tokens).
- Ground-truth `has_answer` turns sit **93.9%** in `User:` turns (838/892) and **6.1%** in `Assistant:` turns (54/892, primarily `single-session-assistant`).
- Naive exchange pruning that drops non-matching `User:` turns severely degrades recall (`multi-session` drops to 69.6%, `single-session-preference` to 63.3%) because semantically retrieved user facts often lack exact keyword overlap.
- Keeping all `User:` turns plus deterministically selecting the top-N query-relevant `Assistant:` turns (IDF-weighted lexical coverage + proper noun boost + retrieval rank prior) achieves:
  - **Top-6 `Assistant:` turns:** ~27.7K chars (**~6.1K tokens/query, -78%**), **99.9%** `turnCov` / **99.8%** `turnAll`.
  - **Top-8 `Assistant:` turns / 32K char budget:** ~31.8K–32.0K chars (**~7.0K tokens/query, -75%**), **100.0%** `turnCov` / **100.0%** `turnAll` (zero gold turns lost across all 500 cases).

### Planned Implementation
- Add a deterministic dialogue-aware context packer in `src/retrieval/` (reusing `parse_dialogue_turns` / `group_turns_into_exchanges` from `src/core/chunking/` and `content_tokens` / `proper_noun_tokens` / `idf_weighted_coverage` from `src/retrieval/expand.rs`).
- Leave non-dialogue raw records (logs, notes, tool receipts) intact; apply focused assistant-turn selection only to multi-turn dialogue records exceeding a length threshold.
- Wire into `eling recall` / hook context rendering (optional or budgeted) and `examples/bench_longmemeval` (`--qa-focus-mode` / `--qa-max-assistant-turns` or `--qa-max-context-chars` budget) and re-run blind E2E LongMemEval-S CI to verify QA accuracy + token reduction.

---

## 4. Write-Path Secret & Credential Redaction Layer — Planned

Add a deterministic, zero-LLM secret redaction pass before writing L0 events (`append_event`, `Stop` transcript ingestion, and `PostToolUse` shell receipts/errors) so credentials accidentally typed in chat or shell arguments are masked before touching SQLite or downstream sleep consolidation.

### Scope
- **Pattern coverage:** `.env` key-value assignments, inline shell env vars (`API_KEY=xxx ...`, `DB_PASS=...`), bearer/basic auth headers, JWTs, common provider API tokens (`sk-...`, `ghp_...`, `AKIA...`, etc.), and database connection strings with embedded passwords (`postgres://user:pass@...`, `mysql://...`, `redis://...`).
- **Write-path placement:** Run centrally before `store.append_event` (plus `format_tool_receipt` / `format_tool_failure_receipt` in `src/hooks/mod.rs`) so both hook-captured turns and manual `eling ingest` / `eling remember` benefit consistently.
- **Safety defaults:** Enabled by default with deterministic `[REDACTED:<kind>]` placeholders, configurable allow/bypass rules for local debugging if needed, and zero impact on normal code/symbol recall.

---

## 5. Centralized Server Mode (`eling serve`) & Docker Packaging — Later

Multi-user shared space HTTP server built on top of the local centralized `~/.eling/memory.db` schema (see [`docs/PLAN.md`](docs/PLAN.md)), paired with self-hosted Docker distribution:

- **HTTP Server (`eling serve`):** lightweight HTTP API exposing core operations (`/health`, `/v1/ingest`, `/v1/remember`, `/v1/recall`, `/v1/grep`, `/v1/timeline`, `/v1/status`, `/v1/sleep`) over SQLite WAL, with bearer-token auth and existing `space`, `author`, and provenance isolation.
- **Remote CLI Client Mode:** optional `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` configuration so existing CLI commands and harness hooks can talk to a shared `eling serve` instance without changing agent workflows.
- **Docker Packaging:** multi-stage `Dockerfile` + `.dockerignore` with a persistent `/data` volume (`ELING_DB_PATH=/data/memory.db`) and a `docker-compose.yml` template (including an optional `ollama` / `llama-server` sidecar profile for local embeddings).
- **CI Verification & Publishing:** build and smoke-test the container in GitHub Actions (`ubuntu-latest`, verifying `eling serve` startup, `/health`, and write/recall round-trip) and publish multi-arch (`linux/amd64`, `linux/arm64`) images to GHCR on `v*` tags in [`.github/workflows/release.yml`](.github/workflows/release.yml).
