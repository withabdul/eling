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

## 2. Hermes Agent Integration (`MemoryProvider` Plugin + `eling` Skill) — Completed

Native integration for Nous Research's **Hermes Agent** using its `MemoryProvider` plugin slot paired with the existing [`skills/eling/SKILL.md`](skills/eling/SKILL.md) skill:

- **Thin zero-dependency Python plugin** ([`integrations/hermes/`](integrations/hermes/) -> `$HERMES_HOME/plugins/eling/`, stdlib only) delegating to the centralized `~/.eling/bin/eling` binary and `~/.eling/memory.db` store (shared across Antigravity, Codex, Cursor, OpenCode, and Hermes).
- **Lifecycle mapping:**
  - `initialize(session_id, **kwargs)` -> captures a frozen standing-rules snapshot (`~/.eling/AGENTS.md`) and triggers `eling hook --harness hermes session-start` in a context-preserving daemon thread (`spawn_context_thread`).
  - `system_prompt_block()` -> returns the byte-identical frozen session-start snapshot (never re-reads disk or injects dynamic timestamps mid-session).
  - `prefetch(query, *, session_id="")` -> runs `eling hook --harness hermes pre-invocation` (EN/ID fast-path directives + 3-path hybrid recall + delta tracking) via Hermes's native sidecar path.
  - `sync_turn(user, assistant, *, session_id="", messages=None)` -> non-blocking zero-LLM verbatim L0 append (`<5 ms`) via `spawn_context_thread`.
  - `on_pre_compress(messages, *, require_checkpoint=False)` (Checkpoint API v2) & `on_session_end(messages)` -> durably flush pending turns and trigger detached one-shot `eling sleep`.
  - `on_memory_write()` -> optional mirror from built-in `MEMORY.md` (`mirror_memory_writes`, off by default).
  - `get_tool_schemas()` -> static across the session; empty `[]` by default (CLI + `eling` skill), or 4 fallback CLI tools (`eling_recall`, `eling_grep`, `eling_remember`, `eling_forget`) when `expose_tools` is enabled for non-shell environments.
- **Observer hook (`post_tool_call`):** forwards tool outcomes to `eling hook --harness hermes post-tool-use` to record verified shell receipts and tool-failure clustering (`procedural_skill`).
- **Rust adapter:** dedicated `--harness hermes` normalization and direct turn ingestion in [`src/hooks/hermes.rs`](src/hooks/hermes.rs) and [`src/hooks/adapter/mod.rs`](src/hooks/adapter/mod.rs).

---

## 3. Dialogue-Aware Focused Context Packing (Zero-LLM Token Reduction) — Implemented

Reduce read-time prompt context from ~28K tokens/query to **~6.1K–7.0K tokens/query (-75% to -78%)** while preserving `eling`'s `$0` write-time LLM architecture and verbatim L0 ledger.

### Motivation & Offline Simulation Findings (LongMemEval-S, N=500)
- In top-10 retrieved LongMemEval-S sessions (~130K chars / ~28.1K prompt tokens), **88.5%** (`113K chars`) consists of verbose `Assistant:` turns, while all `User:` turns across all 10 sessions total only **11.5%** (`14.7K chars` / ~3.2K tokens).
- Ground-truth `has_answer` turns sit **93.9%** in `User:` turns (838/892) and **6.1%** in `Assistant:` turns (54/892, primarily `single-session-assistant`).
- Naive exchange pruning that drops non-matching `User:` turns severely degrades recall (`multi-session` drops to 69.6%, `single-session-preference` to 63.3%) because semantically retrieved user facts often lack exact keyword overlap.
- Keeping all `User:` turns plus deterministically selecting the top-N query-relevant `Assistant:` turns (IDF-weighted lexical coverage + proper noun boost + retrieval rank prior) achieves:
  - **Top-6 `Assistant:` turns:** ~27.7K chars (**~6.1K tokens/query, -78%**), **99.9%** `turnCov` / **99.8%** `turnAll`.
  - **Top-8 `Assistant:` turns / 32K char budget:** ~31.8K–32.0K chars (**~7.0K tokens/query, -75%**), **100.0%** `turnCov` / **100.0%** `turnAll` (zero gold turns lost across all 500 cases).

### Implementation
- Added deterministic dialogue-aware context packer in [`src/retrieval/focus.rs`](src/retrieval/focus.rs) and `render_focused_context_blocks` in [`src/retrieval/render.rs`](src/retrieval/render.rs), reusing `parse_dialogue_turns` / `split_leading_iso_header` from [`src/core/chunking/dialogue.rs`](src/core/chunking/dialogue.rs) and `content_tokens` / `proper_noun_tokens` / `idf_weighted_coverage` from [`src/retrieval/expand.rs`](src/retrieval/expand.rs).
- Leaves non-dialogue raw records (logs, notes, tool receipts) and short dialogues (`< 1,200` chars) untouched; retains all `User:` turns verbatim plus top-8 query-relevant `Assistant:` turns by default (`DEFAULT_MAX_ASSISTANT_TURNS = 8`, optional `max_context_chars` budget, env overrides via `ELING_CONTEXT_FOCUS`, `ELING_CONTEXT_MAX_ASSISTANT_TURNS`, `ELING_CONTEXT_MAX_CHARS`).
- Wired by default into `eling recall` (with `--full` / `--no-focus`, `--max-assistant-turns`, `--max-context-chars`), `PreInvocation` hooks ([`src/hooks/handlers.rs`](src/hooks/handlers.rs)), and legacy MCP search ([`src/mcp/query.rs`](src/mcp/query.rs)).
- Wired opt-in benchmark flags (`--qa-focus-mode off|focused`, `--qa-max-assistant-turns`) into [`examples/bench_longmemeval/`](examples/bench_longmemeval/) and [`.github/workflows/e2e-benchmark.yml`](.github/workflows/e2e-benchmark.yml) (`off` by default for replay compatibility; ready for blind E2E LongMemEval-S CI verification).

---

## 4. Write-Path Secret & Credential Redaction Layer — Completed

Deterministic, zero-LLM, zero-extra-dependency secret redaction pass before writing L0 events, L1 curated items, and tool receipts/errors, plus in-place scrubbing for existing databases:

- **Pure-Rust scanner ([`src/core/redact/`](src/core/redact/)):** Masks PEM private keys (`[REDACTED:private_key]`), DB/URI embedded passwords preserving host (`[REDACTED:connection_string]`), Bearer/Basic/API-key auth headers (`[REDACTED:auth_header]`), JWTs (`[REDACTED:jwt]`), common provider API tokens (`sk-...`, `ghp_...`, `AKIA...`, `AIza...`, `xoxb-...`, etc. -> `[REDACTED:api_key]`), and `.env` / inline shell / PowerShell `$env:` / JSON-YAML secret assignments (`[REDACTED:env_secret]`) while ignoring placeholders, env var refs, non-secret metadata keys, and normal code expressions.
- **Write-path placement:** Runs centrally inside `MemoryStore::append_event` ([`src/store/events.rs`](src/store/events.rs)), `MemoryStore::insert_item` ([`src/store/items/graph.rs`](src/store/items/graph.rs)), `store_remembered_item` ([`src/core/fast_path.rs`](src/core/fast_path.rs)), and pre-truncation in `format_tool_receipt_with_redaction` / `format_tool_failure_receipt_with_redaction` ([`src/hooks/receipts.rs`](src/hooks/receipts.rs)).
- **Configuration & bypass:** Enabled by default; configurable via `~/.eling/config.json` and `.eling.json` (`redaction.enabled`, `allow_values`, `allow_keys`, `disabled_kinds`), environment variables (`ELING_REDACT`, `ELING_REDACT_ALLOW`, `ELING_REDACT_ALLOW_KEYS`, `ELING_REDACT_DISABLE_KINDS`), and `--no-redact` on `eling ingest` / `eling remember`.
- **Existing DB scrubbing (`eling redact`):** Safe dry-run by default (`eling redact --dry-run`) and transactional in-place scrubbing with `--apply` (`src/store/redact.rs`, `src/cli/redact.rs`) that updates `memory_events`, `memory_items`, FTS5 indexes, clears stale vectors, and re-syncs `AGENTS.md`.

---

## 5. Centralized Server Mode (`eling serve`) & Docker Packaging — Implemented

Optional multi-user shared space HTTP server on top of the centralized `memory.db` schema, with self-hosted Docker distribution. The guide is [`docs/server.md`](docs/server.md).

- **HTTP Server (`eling serve`, [`src/server/`](src/server/)):** `/health` plus `/v1/ingest`, `/v1/remember`, `/v1/recall`, `/v1/grep`, `/v1/forget`, `/v1/timeline`, `/v1/status`, `/v1/sleep`, `/v1/rules`, and `/v1/hook` over SQLite WAL, with bearer-token auth and the existing `space`, `author`, and provenance model.
- **Remote CLI Client Mode ([`src/remote/`](src/remote/)):** `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` route CLI commands and harness hooks to a shared instance without changes to agent workflows. Commands that need direct database access run on the server host.
- **Docker Packaging:** multi-stage [`Dockerfile`](Dockerfile), `.dockerignore`, persistent `/data` volume, and [`docker-compose.yml`](docker-compose.yml) with optional `ollama` and `llama-server` profiles.
- **CI Verification & Publishing:** container build and smoke test in [`.github/workflows/ci.yml`](.github/workflows/ci.yml), and multi-arch (`linux/amd64`, `linux/arm64`) GHCR images on `v*` tags in [`.github/workflows/release.yml`](.github/workflows/release.yml).

### Possible Follow-Ups (Not Planned)

- Per-user tokens with per-space permissions. Today, all token holders can access every space.
- Remote support for `review`, `conflicts`, `trust`, and `redact`.
