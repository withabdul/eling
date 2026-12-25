# Changelog

All notable changes to `eling` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.7.0] - 2026-12-25

### Added
- **Shared Server Mode (`eling serve`) & Remote Client:**
  - Added an optional HTTP/JSON server over the existing `memory.db` with bearer-token auth, body and result limits, and in-process sleep consolidation (`src/server/`).
  - Added remote mode for the CLI and all harness hooks through `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` (`src/remote/`). Hooks upload transcript turns incrementally, sync `AGENTS.md`, and fail open when the server is not available. Hermes reports the error, so that `on_pre_compress(require_checkpoint=True)` can stop.
- **Docker Packaging:** Added `Dockerfile`, `.dockerignore`, and `docker-compose.yml` (optional `ollama` / `llama-server` profiles), a container smoke test in CI, and multi-arch GHCR images on release tags.
- **Cursor `sessionStart` hook** that injects active standing rules as `additional_context`.
- **Hermes plugin `0.2.0`:** Added `on_session_switch` and removal mirroring from `previous_content`.
- CI parse checks for the integration templates.

### Changed
- **OpenCode plugin** now runs fast-path directives and recall on `chat.message`, injects the recalled context, and captures the last user and assistant turn on `session.idle`.
- Reorganized `README.md` and the guides from first use to internals, and moved benchmark details to `docs/benchmarks/README.md`.
- Updated all guides and the `eling` skill for `redact`, `embed`, `integrations`, `update`, `serve`, and focused context.

### Fixed
- **Codex `hooks.json` template** now uses the nested format that Codex requires. The earlier `SessionStart`, `UserPromptSubmit`, and `Stop` entries did not run. Existing users must update `~/.codex/hooks.json` (see [`docs/integrations.md`](docs/integrations.md)).
- `Stop` now reads Codex rollout transcripts and nested Cursor transcripts, and skips text that Codex injects.
- Antigravity `invocationNum` is now read as 0-indexed, so the pre-invocation hook runs one time for each user turn.
- Hermes tool receipts now have unique call IDs, and mirrored memory writes keep the session in which they started.
- `Stop` no longer skips a transcript line that the agent has not finished writing.
- Corrected the default rules path in the generic MCP template.

## [0.6.1] - 2026-12-10

### Added
- **CLI Embedding Installer & `~/.eling/config.json` Fallback (`eling embed` / `eling embedding`):**
  - Added `eling embed install [ollama|llama-server|openai-compatible]` to configure local or OpenAI-compatible embeddings directly from the CLI anytime after initial installation without restarting the shell.
  - Supports `ollama` (pulls `embeddinggemma-2` fail-open, `--no-pull` opt-out), `llama-server` (writes `eling-embed-server` launchers in `~/.eling/bin` with URL host/port extraction and safe shell-argument validation), and custom `openai-compatible` endpoints (`--url`, `--model`, `--api-key`, `--dims`, `--timeout-ms`).
  - Added `eling embed status [--json]` to inspect effective provider, source (`env`/`config`/`none`), redacted saved config, active `ELING_EMBED_*` overrides, local binary availability, and launchers.
  - Added `eling embed uninstall [--json]` (aliases `disable`, `remove`) to clear the saved `embed` section from `~/.eling/config.json` and remove local `eling-embed-server` launchers.
  - Added `EmbedFileConfig` (`embed` in `~/.eling/config.json`) as automatic fallback for `EmbedderConfig::from_env` and `from_env_for_sleep`, while keeping `ELING_EMBED_*` environment variables as the highest-priority override.
- **Crates.io Release Automation:**
  - Added crates.io package metadata in `Cargo.toml` and automated `cargo publish --locked` job to `.github/workflows/release.yml`.

## [0.6.0] - 2026-12-10

### Added
- **Hermes Agent Integration & `eling integrations` CLI:**
  - Added zero-dependency Python `MemoryProvider` plugin (`integrations/hermes/`) and native Rust `--harness hermes` hook adapter (`src/hooks/hermes.rs`) sharing the centralized `~/.eling/memory.db` store across Antigravity, Codex, Cursor, OpenCode, and Hermes.
  - Supports frozen session-start `AGENTS.md` snapshots, `prefetch` hybrid recall, non-blocking `<5 ms` L0 turn sync, Checkpoint API v2 (`on_pre_compress`), `post_tool_call` receipt recording, optional `MEMORY.md` mirroring, and optional static fallback tool schemas.
  - Added `eling integrations` CLI subcommand (`src/cli/integrations/`) and updated `install.sh` / `install.ps1` with Hermes wiring.
- **Dialogue-Aware Focused Context Packing (Zero-LLM Token Reduction):**
  - Added deterministic dialogue-aware context packer (`src/retrieval/focus.rs`) and `render_focused_context_blocks` (`src/retrieval/render.rs`) that retains all `User:` turns verbatim plus the top-8 query-relevant `Assistant:` turns (cutting long-dialogue prompt size by ~75% while leaving non-dialogue records and short dialogues `< 1,200` chars untouched).
  - Enabled by default in `eling recall` (with `--full` / `--no-focus`, `--max-assistant-turns`, `--max-context-chars`), `PreInvocation` hooks, and MCP search, with env overrides (`ELING_CONTEXT_FOCUS`, `ELING_CONTEXT_MAX_ASSISTANT_TURNS`, `ELING_CONTEXT_MAX_CHARS`).
  - Added opt-in `--qa-focus-mode off|focused` and `--qa-max-assistant-turns` flags to `bench_longmemeval` and `.github/workflows/e2e-benchmark.yml`.
- **Write-Path Secret & Credential Redaction Layer + `eling redact`:**
  - Added pure-Rust, zero-LLM secret scanner (`src/core/redact/`) masking PEM private keys, URI/DB embedded passwords (preserving host), Bearer/Basic/API-key auth headers, JWTs, provider API keys, and `.env` / shell / PowerShell / JSON-YAML secret assignments while ignoring placeholders, env refs, code expressions, and `UPPER_SNAKE_CASE` prose identifiers.
  - Wired centrally into `append_event`, `insert_item`, `eling remember` fast-path, and pre-truncation tool receipts/failure logs; configurable via `config.json` / `.eling.json` (`redaction.*`), env vars (`ELING_REDACT*`), and `--no-redact`.
  - Added `eling redact` (`--dry-run` default, `--apply` transactional scrub) to clean existing `memory_events` and `memory_items`, refresh FTS5 indexes, clear stale vectors, and re-sync `AGENTS.md`.

### Changed
- Refactored large CLI and store modules into focused sub-modules (`<400` LoC per file).
- Documented local data privacy governance, categorized features table in `README.md`, and skipped CI runs on docs/metadata-only commits.
- Replaced `LICENSE` with canonical Apache-2.0 text.

## [0.5.4] - 2026-12-09

### Added
- **CLI Self-Updater (`eling update` / `eling upgrade`):**
  - Added `eling update [--check] [--version <TAG>] [--force] [--json] [--repo <OWNER/REPO>]` (`src/cli_update.rs`) to check GitHub Releases and replace the currently running `eling` binary in place without opening or locking `memory.db`.
  - Streams platform-matched release archives (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-apple-darwin`) while computing SHA-256 digests and verifies them against `SHA256SUMS.txt` (fail-closed on mismatch or missing entry; fail-open with warning for legacy releases that predate `SHA256SUMS.txt`).
  - Performs safe rename-and-swap with rollback on Windows and atomic rename (`0o755`) on Unix, with zero extra Cargo crate dependencies.
- **Release Checksums:** Updated `.github/workflows/release.yml` to generate and upload `SHA256SUMS.txt` alongside all release archives.
- **Verified Latency Benchmarks Documentation:** Added `docs/benchmarks/LATENCY.md` and summary tables in `README.md` / `docs/README.md` with exact `p50`/`p95`/`p99` percentiles derived from committed CI JSONL receipts (`10 ms` FTS5-only / `51 ms` Hybrid pure recall on LoCoMo, `96 ms` / `150 ms` full-case ingest + recall on LongMemEval-S, plus E2E QA LLM latency breakdown and a reproducible verification script).

## [0.5.3] - 2026-12-09

### Fixed
- **Chunking UTF-8 safety (#2):** Replaced raw byte-index slicing in `strip_leading_iso_header` with UTF-8-safe prefix/suffix stripping and strict RFC-3339 / `YYYY-MM-DD` validation, preventing runtime panics on emoji/CJK headers and preserving non-ISO bracketed lines.
- **Sleep lease & consolidation reliability (#3):**
  - Switched `try_acquire_lease` and `record_injected_ids` transactions from `BEGIN DEFERRED` to `TransactionBehavior::Immediate` to eliminate `SQLITE_BUSY` upgrade races across concurrent `eling sleep` workers.
  - Added `MemoryStore::renew_lease` heartbeat renewal inside long embedding/re-embed loops.
  - Isolated per-item `ElingError::InvalidInput` errors during consolidation, failure distillation, and episodic folding so one rejected candidate no longer aborts the full sleep cycle.
- **Retrieval packing, embedder resilience, and vector math (#4):**
  - Enforced `raw_slot_limit` during candidate selection with explicit `CandidateKind` packing so excess raw events no longer spill into `distilled_notes` (`[ITEM | note | ...]`), and scaled CLI/MCP `raw_slot_limit` proportionally (`limit.div_ceil(2)`).
  - Made `OllamaEmbedder` and `OpenAiEmbedder` honor `fail_open` on HTTP `200` non-JSON bodies, and sorted `OpenAiEmbedder` responses by `index`.
  - Sanitized `NaN` / `Inf` components in `normalize_vector` and `cosine_similarity`.
- **Configuration, hooks, transcript parsing, and docs (#5):**
  - Added `expand_tilde_path` (`~`, `~/`, `~\`) for `ELING_DB_PATH`, `GlobalConfig.db_path`, `ELING_RULES_PATH`, and `PLUGIN_ROOT`.
  - Updated Cursor `PreInvocation` hook to execute fast-path directives directly without wasted recall/embedding calls or `conversation_injections` writes.
  - Fixed transcript byte-offset tracking to slice raw `&[u8]` lines across invalid UTF-8 bytes and preserved trailing user text on unclosed XML wrapper tags.
  - Aligned `README.md` RRF constant documentation with `RANK_K = 20.0`.

### Changed
- Relicensed the project from MIT to Apache-2.0 with `NOTICE`.
- Added community governance files (`CODE_OF_CONDUCT.md`, `CONTRIBUTING.md`, `SECURITY.md`, PR template, and GitHub issue templates routing questions to Discussions).

## [0.5.2] - 2026-12-08

### Added
- Cross-platform setup scripts (`install.sh` and `install.ps1`) with harness wiring, skill setup, and local EmbeddingGemma 2 configuration.
- Blind E2E LongMemEval-S QA and blind LoCoMo retrieval benchmark runners and CI workflows.

### Changed
- Removed query facet decomposition after ablation testing.
- Refined abstention guardrail and HTTP 429 retry handling with `Retry-After`.

## [0.5.1] - 2026-12-07

### Added
- `eling remember`, `eling status`, stdin ingestion, `--all-projects`, and centralized `~/.eling` default home.
- Published `skills/eling/` for `npx skills@latest add withabdul/eling`.
