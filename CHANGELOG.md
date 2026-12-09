# Changelog

All notable changes to `eling` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
