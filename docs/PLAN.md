# Eling Plan

## 1. General Decisions API (System One Layer) — Implemented
Provider-agnostic `DecisionClient` trait (`src/http/decision/`) with closed-set, zero-output-token primitives (`noul`, `choice`, `score` + calibrated `confidence`) and fail-open fallback to `heuristic`.

- **Providers (`ELING_DECISION_PROVIDER`):**
  - `heuristic` (default, offline zero-API)
  - `gemini` (Gemini Decisions API `/v1beta/decisions`, batch questions over shared `input`)
  - `jev` (TypeSafe AI Jev `/decide` adapter)
  - `http` (generic/self-hosted Decisions API endpoint using standard `noul`/`choice`/`score` schema)
- **Integration points:**
  - Sleep admission / salience gate (`noul` / `score`)
  - `ItemType` classification (`choice`: `standing_rule`, `preference`, `semantic_fact`, `procedural_skill`, `episodic_note`, `drop`)
  - CRT conflict / supersede & prompt-poisoning checks (`noul` / `choice` with calibrated confidence)
  - Optional `PreInvocation` recall candidate filter / reranker (`ELING_DECISION_PREINVOCATION_FILTER=1`)

## 2. Memory Curation (Manual + Automated Upgrade) — Implemented
- **Manual review workflow (CLI `eling review` + MCP `memory_review`):** list/inspect `unverified` and `CONTESTED` items; approve, reject/purge, edit content/type, or resolve contested claims with automatic `AGENTS.md` sync.
- **Automated upgrade (opt-in):** semantic deduplication over stored item vectors (`--semantic-dedup` / `ELING_SLEEP_SEMANTIC_DEDUP=1`) & LLM-assisted episodic note folding/summarization (`--llm-fold` / `ELING_SLEEP_LLM_FOLD=1`), kept opt-in alongside the zero-LLM default.

## 3. Centralized Server Mode — Implemented
- **Server (`eling serve`, `src/server/`):** HTTP/JSON API over the existing `memory.db` schema with one shared bearer token, bounded worker threads, and in-process sleep consolidation.
- **Remote client (`src/remote/`, `src/cli/remote.rs`):** `ELING_SERVER_URL` + `ELING_SERVER_TOKEN` route CLI commands and lifecycle hooks to the server. Local mode stays the default.
- **Trust boundary:** all token holders trust each other. Per-user tokens and per-space permissions are not implemented.
- See [Shared Server & Docker](server.md).
