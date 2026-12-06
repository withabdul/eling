# eling

> **Local-first, high-recall long-term memory engine and Antigravity plugin for AI coding agents — built in Rust as a single SQLite-backed binary.**

*Eling* (Javanese for *"to remember / stay mindful"*) gives personal AI assistants and coding agents reliable long-term memory without cloud lock-in, heavy vector databases, or expensive per-message LLM write calls.

---

## Why `eling` Exists (For Humans)

Most AI memory tools either dump raw chat logs into prompts (burning tokens and burying important rules) or call an LLM on every message to summarize facts (slow, expensive, and lossy).

`eling` uses a **Split-Plane Architecture** grounded in 2025–2026 memory research:

1. **Never lose raw facts (`$0` write cost):** Every turn and verified tool receipt is stored verbatim in a local SQLite (`WAL`) database with an ISO-8601 timestamp and SHA-256 hash — zero LLM calls on the write path.
2. **Remember rules where models actually obey them:** Standing rules and user preferences are rendered into a compact static block (`rules/AGENTS.md`, <180 lines / <20 KB) placed at the top of the prompt for high compliance and prompt-cache reuse.
3. **Recall from 3 complementary paths:** Full-text BM25 (`FTS5`), local dense embeddings (`EmbeddingGemma 2` via Ollama/OpenAI-compatible API or optional local ONNX), and 1-to-2-hop entity graph traversal — fused with Reciprocal Rank Fusion (`k=60`), Selective Query Expansion (SQE), and exact literal `grep` fallback for code symbols and error codes.
4. **Consolidate while idle (One-Shot Sleep):** An ephemeral detached background worker runs under a PID+TTL lease lock to anchor relative dates to ISO-8601, cluster and prune repeated tool failures, fold same-day related episodic notes, decay unused stale items, backfill embeddings, and exit immediately.
5. **Truly forget on command:** Saying *"Forget X"* or *"Lupakan X"* permanently scrubs matching raw events, derived items (with lineage repair), FTS5 rows, vectors, graph links, and `rules/AGENTS.md`.

---

## Architecture Overview

```mermaid
flowchart TD
    In["User Turn / Tool Outcome"] --> Write["Write Path (Zero-LLM, <5 ms)"]
    Write --> L0["L0: Immutable Verbatim Ledger\nSQLite WAL + ISO-8601 + SHA-256 + scope_uri"]
    L0 --> FTS["FTS5 BM25 Index"]
    L0 --> VEC["Local Dense Vectors\n(Ollama / OpenAI / ONNX)"]
    L0 --> GRAPH["Entity & Link Micro-Graph\n(memory_entities + memory_links)"]

    L0 -. "Off-Path One-Shot Sleep\n(PID+TTL Lease)" .-> Sleep["Sleep Consolidator\nAnchor Dates • RSPM Failures • Fold Notes • Decay • Backfill Vectors"]
    Sleep --> Rules["Static Standing Rules\nrules/AGENTS.md (<180 lines)"]
    Sleep --> L1["L1: Curated Memory Items\nsupersedes_id • source_event_ids • status"]

    Query["Query / PreInvocation Hook"] --> RRF["3-Path Hybrid Recall + RRF (k=60)\n+ SQE + Literal Grep Fallback + Near-Dedupe"]
    FTS & VEC & GRAPH & L1 --> RRF
    Rules & RRF --> Render["Chronological Context Renderer\nStanding Rules -> Evidence -> Contested -> Recent -> Guardrail"]
```

---

## Quick Start (For Humans)

### 1. Install as an Antigravity Plugin

Download the release archive (`eling-<target>.zip` or `.tar.gz`) from GitHub Releases and extract the `eling/` folder into:

```text
~/.gemini/config/plugins/eling/
```

The plugin automatically wires:
- **Lifecycle Hooks** (`SessionStart`, `PreInvocation`, `Stop`, `PostToolUse`) via `plugin/hooks.*.json`
- **MCP Server** (`eling mcp`) via `plugin/mcp_config.*.json`
- **Standing Rules File** (`rules/AGENTS.md`)

### 2. Use Directly via CLI

```bash
# Store a verbatim event (zero-LLM write)
eling ingest --verified "Migrated primary database to PostgreSQL"

# Hybrid recall (FTS5 + Vector + Entity Graph + SQE + Recent Turns)
eling recall "primary database"

# Point-in-time historical recall (time-travel)
eling recall --as-of 2026-06-01T00:00:00Z "primary database"

# Exact literal or wildcard (*) search for error codes, file paths, or symbols
eling grep "ECONNREFUSED*"

# Inspect chronological L0 event ledger
eling timeline --limit 20

# Run one-shot off-path consolidation manually
eling sleep --json

# Permanently scrub a topic across all tables, indexes, and AGENTS.md
eling forget "temporary staging token"
```

### 3. Fast-Path Directives in Natural Chat (EN + ID)

You do not need CLI commands during normal coding sessions. Start a message with a directive and `eling` applies it immediately in `PreInvocation`:

| Intent | English Triggers | Indonesian Triggers | Effect |
|---|---|---|---|
| **Store Standing Rule** | `Remember:`, `Remember that ...`, `Always ...`, `Never ...`, `From now on, ...` | `Ingat:`, `Ingat bahwa ...`, `Selalu ...`, `Jangan pernah ...`, `Mulai sekarang, ...` | Stored immediately (`user_confirmed`), supersedes conflicting rule, syncs `rules/AGENTS.md` |
| **Store Preference** | `I prefer ...`, `My preference is ...` | `Saya lebih suka ...`, `Aku lebih suka ...` | Stored as `preference`, supersedes older preference on same topic |
| **Hard-Scrub Forget** | `Forget ...`, `Forget about ...`, `Delete memory ...`, `Erase memory ...` | `Lupakan ...`, `Lupakan tentang ...`, `Hapus memori ...` | Deletes matching events, dependent items, FTS5, vectors, links, and updates `AGENTS.md` |

> Questions ending with `?` or starting with *"Remember when..." / "Ingat kapan..."* are ignored by the fast-path so normal questions never turn into rules.

---

## AI Agent Reference (Machine-Oriented Contract)

This section provides exact interfaces, invariants, and schemas for AI agents operating or modifying `eling`.

### MCP Server Tools (`eling mcp`, JSON-RPC 2.0 over stdio)

| Tool | Purpose | Required Args | Optional Args |
|---|---|---|---|
| `memory_search` | 3-path hybrid recall (FTS5 + vectors + entity graph + SQE + literal fallback) | `query` (`string`) | `scope_uri`, `as_of` (ISO-8601), `limit` (`1..50`), `recent_turns` (`0..10`) |
| `memory_timeline` | Chronological verbatim L0 event inspection | *(none)* | `scope_uri`, `since` (ISO-8601), `until` (ISO-8601), `limit` (`1..100`) |
| `memory_grep` | Exact literal or `*` glob search on raw L0 events for error codes, paths, symbols | `pattern` (`string`) | `scope_uri`, `case_sensitive` (`bool`), `limit` (`1..50`) |
| `memory_forget` | Complete unlearning + lineage repair + `AGENTS.md` sync | `query` (`string`) | `scope_uri` |

### Rendered Context Block Contract

`render_context_blocks` emits sections in strict deterministic order:

1. `[STANDING RULES & ACTIVE PREFERENCES]` *(when `include_standing_rules = true`; hooks omit this because `rules/AGENTS.md` is already loaded at prefix)*
2. `[RETRIEVED EVIDENCE — CHRONOLOGICAL]` *(raw verbatim slots `[RAW | ...]` + curated items `[ITEM | ...]`, sorted ascending by ISO-8601 timestamp)*
3. `[CONTESTED CLAIMS — VERIFY PROVENANCE]` *(present when active conflicting claims are marked `contested`)*
4. `[RECENT RAW TURNS]` *(present when `recent_turns_limit > 0`)*
5. `[VERIFICATION & ABSTENTION GUARDRAIL]` *(instructs reader to prefer latest active timestamps, surface both sides of `CONTESTED` claims, and abstain when evidence is absent)*

### Core Invariants

- **Scope Isolation:** Every query pre-filters `scope_uri` (format: `user:me/proj:<slug>` or `org:<org>/proj:<name>/agent:<id>`, wildcard `user:me/proj:*`) **before** ranking.
- **Verifier-Gated Skills:** `ItemType::ProceduralSkill` requires `VerificationStatus::ToolVerified` or `VerificationStatus::UserConfirmed`. Unverified events are downgraded to `EpisodicNote`.
- **Lineage & Unlearning:** Curated items store `source_event_ids`. Superseding or forgetting a source event repairs or removes dependent items so stale or deleted facts cannot resurface.
- **Delta Injection:** `PreInvocation` tracks injected record IDs per `conversationId` (`conversation_injections`) and skips mid-turn re-injection (`invocationNum > 1`).
- **Fail-Open Hooks:** Embedding calls respect a strict timeout budget (`ELING_EMBED_TIMEOUT_MS`) and fall back gracefully to FTS5 + entity graph + literal grep if the embedding endpoint is unreachable.

### Configuration (Environment Variables)

| Variable | Default | Description |
|---|---|---|
| `ELING_DB_PATH` | `$PLUGIN_DATA/memory.db` or `./eling.db` | SQLite database file path |
| `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md` | Auto-generated standing rules markdown path |
| `ELING_SCOPE_URI` | Auto-derived `user:me/proj:<cwd>` | Explicit Scope URI override |
| `ELING_EMBED_PROVIDER` | `none` | `ollama`, `openai`, `onnx` (with `--features local-onnx`), or `none` |
| `ELING_EMBED_MODEL` | `embeddinggemma-2` | Embedding model identifier (auto-applies EmbeddingGemma task prefixes) |
| `ELING_EMBED_URL` | `http://127.0.0.1:11434` (`ollama`) / `https://api.openai.com/v1` (`openai`) | Embedding server base URL |
| `ELING_EMBED_API_KEY` | *(unset)* | Optional Bearer token for OpenAI-compatible embedding endpoints |
| `ELING_EMBED_DIMS` | *(full)* | Optional Matryoshka truncation dimension (e.g., `256`, `512`, `768`) |
| `ELING_EMBED_TIMEOUT_MS` | `150` (hook / fail-open) | Request timeout budget in milliseconds |
| `ELING_LLM_PROVIDER` | `heuristic` | Sleep consolidator extractor: `gemini`, `openai`, or `heuristic` (zero-API) |
| `ELING_LLM_MODEL` | `gemini-2.5-flash-lite` / `gpt-4o-mini` | Model used for off-path sleep consolidation |
| `ELING_LLM_URL` | Provider default | Optional base URL override for sleep LLM API |
| `ELING_LLM_API_KEY` | Falls back to `GEMINI_API_KEY` / `OPENAI_API_KEY` | API key for sleep LLM consolidation |
| `ELING_LLM_TIMEOUT_MS` | `20000` | Request timeout budget (ms) for sleep consolidation calls |
| `ELING_SLEEP_WATERMARK_TOKENS` | `15000` | Unconsolidated token threshold that triggers detached sleep on `Stop` |

---

## Codebase Map

See [GLOSSARY.md](GLOSSARY.md) for domain terminology.

```text
src/
├── core/
│   ├── domain.rs        # ScopeUri, MemoryEvent, MemoryItem, RecallQuery, vector math
│   ├── error.rs         # ElingError and Result alias
│   ├── fast_path.rs     # EN + ID remember/forget directive detection and execution
│   └── similarity.rs    # Bilingual stopword tokenizer and Jaccard supersede matching
├── store/
│   ├── schema.rs        # SQLite WAL schema (events, items, entities, links, FTS5, vectors, leases)
│   ├── events.rs        # L0 append, idempotency, timeline, recent turns, pruning
│   ├── items.rs         # L1 CRUD, supersedes chains, lineage repair, decay/aging
│   ├── search.rs        # FTS5 BM25, zero-alloc vector dot product, 1-2 hop entity graph, grep_literal
│   ├── forget.rs        # Transactional hard-scrub unlearning and orphan entity cleanup
│   └── state.rs         # Delta injection state, transcript byte cursors, PID+TTL leases
├── retrieval/
│   ├── mod.rs           # 3-path RRF fusion, SQE trigger, literal fallback, read-time curation
│   ├── expand.rs        # Identifier splitting, bilingual synonym expansion, token coverage
│   └── render.rs        # Deterministic prompt blocks and bounded AGENTS.md renderer
├── sleep/
│   ├── mod.rs           # Lease-guarded one-shot sleep orchestrator
│   ├── curation.rs      # RSPM failure clustering/pruning, MemFolder folding, stale item decay
│   └── heuristic.rs     # Zero-API admission gate, ISO-8601 relative date anchoring, classifier
├── http/
│   ├── mod.rs           # Shared ureq HTTP client helpers
│   ├── embedder.rs      # Ollama, OpenAI-compatible, and optional local-onnx embedders
│   └── llm.rs           # Gemini and OpenAI-compatible off-path sleep consolidation clients
├── hooks/
│   ├── mod.rs           # SessionStart, PreInvocation, Stop, PostToolUse (success + failure)
│   ├── transcript.rs    # Incremental JSONL transcript reader and XML wrapper sanitizer
│   └── process.rs       # Detached sleep worker spawner and cross-platform PID liveness
├── mcp/
│   ├── mod.rs           # Stdio JSON-RPC 2.0 MCP server
│   └── tools.rs         # MCP tool JSON schemas
└── main.rs              # CLI entry point (ingest, recall, grep, forget, timeline, sleep, hook, mcp)

tests/
├── core_tests.rs        # Store, retrieval, fast-path, sleep curation, hooks, and MCP tests
└── eval_harness.rs      # 50-case LongMemEval-style suite + 15 adversarial rule probes
```

---

## CI/CD & Releases

- **Continuous Integration** (`.github/workflows/ci.yml`): Runs `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, unit/integration/eval tests across `ubuntu-latest`, `windows-latest`, and `macos-latest`, plus `--features local-onnx` compilation checks.
- **Release Packaging** (`.github/workflows/release.yml`): Tagging a release (e.g., `git tag v0.1.2 && git push --tags`) builds cross-platform binaries and packages ready-to-install Antigravity plugin archives.

---

## License

Licensed under the [MIT License](LICENSE). Copyright (c) 2026 `withabdul`.
