# Architecture

Eling saves everything word for word, extracts the useful parts later, and gives the agent only what is relevant.

| Part | What it holds | Where |
|---|---|---|
| **Ledger (`L0`)** | Each conversation turn and verified command result, unchanged | `memory_events` table |
| **Curated items (`L1`)** | Rules, preferences, facts, and notes that come from the ledger | `memory_items` table |
| **Standing rules** | A short file that the agent reads in each session | `AGENTS.md` |

Terms are in the [Glossary](../GLOSSARY.md).

Eling is designed as a **single-binary, local-first memory engine** backed by SQLite (`WAL` + `FTS5`). It avoids both extremes of conventional AI memory systems: dumping raw chat logs into prompts (high token cost, poor rule compliance) and calling an LLM on every message write (high latency, API cost, and lossy summarization).

---

## 1. Split-Plane Architecture

Eling separates memory into three cooperative planes: **Verbatim Capture (`L0`)**, **Curated Knowledge (`L1`)**, and **Static Standing Rules (`AGENTS.md`)**, linked by a multi-path hybrid retriever and an ephemeral off-path sleep consolidator.

```mermaid
flowchart TD
    In["User Turn / Tool Outcome / Fast-Path"] --> Write["Write Path (Zero-LLM, <5 ms)"]
    Write --> L0["L0: Immutable Verbatim Ledger\nmemory_events (WAL + ISO-8601 + SHA-256 + scope_uri)"]
    L0 --> FTS["FTS5 BM25 Indexes\nfts_memories + fts_chunks"]
    L0 --> VEC["Local Dense Vectors\nmemory_vectors + memory_chunk_vectors"]
    L0 --> GRAPH["Entity & Link Micro-Graph\nmemory_entities + memory_links"]

    L0 -. "Off-Path One-Shot Sleep\n(PID+TTL Lease)" .-> Sleep["Sleep Consolidator\nAdmission • Date Anchor • CRT • RSPM • Fold • Decay • Backfill"]
    Sleep --> Rules["Static Standing Rules\nrules/AGENTS.md (<=180 lines / <=20 KB)"]
    Sleep --> L1["L1: Curated Memory Items\nmemory_items (supersedes_id • source_event_ids • status)"]
    L1 --> FTS
    L1 --> VEC
    L1 --> GRAPH

    Query["Query / PreInvocation Hook / MCP"] --> Recall["3-Path Hybrid Retriever\nDense + Lexical + Entity + SQE + Literal + Temporal + PRF"]
    FTS & VEC & GRAPH & L1 --> Recall
    Rules & Recall --> Render["Chronological Context Renderer\nRules -> Evidence -> Contested -> Recent -> Guardrail"]
```

### Plane 1: `L0` Immutable Verbatim Ledger (`memory_events`)

- Captures every conversation turn, fast-path command, and verified tool receipt verbatim in UTF-8 without calling an LLM.
- Assigns a monotonic `seq_no`, UUID `id`, ISO-8601 `occurred_at` and `ingested_at`, content `sha256`, `scope_uri`, `author_id`, `actor_role`, `verification_status`, `token_estimate`, and optional `idempotency_key`.
- Immediately indexes full text (`fts_memories`) and dialogue/event chunks (`fts_chunks`, including `is_user_chunk` tagging and date tokens) within the same transaction.

### Plane 2: `L1` Curated Memory Items (`memory_items`)

- Distilled, structured knowledge derived from one or more `L0` events via fast-path directives, `memory_remember`, or off-path `SleepConsolidator`.
- Every item belongs to one of five canonical `ItemType` categories:

| `ItemType` | Purpose | Lifecycle & Gating |
|---|---|---|
| `standing_rule` | Durable behavioral constraints (`Always...`, `Never...`) | Rendered in static `AGENTS.md`; verifier-gated in shared spaces. |
| `preference` | Personal workflow, tool, or style preferences | Rendered in static `AGENTS.md`; supersedes older matching preferences. |
| `semantic_fact` | Concrete architecture decisions, migrations, facts | Verifier-gated in shared spaces; participates in CRT conflict resolution. |
| `procedural_skill` | Verified runbooks, fixes, repeated-failure avoidances | **Always verifier-gated** (`tool_verified` or `user_confirmed` required in any space). |
| `episodic_note` | Time-bound milestones or salient session notes | Subject to same-day MemFolder folding, noise pruning, and stale decay. |

- Lifecycle states (`ItemStatus`): `active`, `superseded`, `contested`, `deleted`.
- Every curated item stores explicit **lineage** (`source_event_ids`) and optional **`supersedes_id`** pointers so history is auditable and unlearning can repair or remove dependent items cleanly.

### Plane 3: Static Standing Rules (`AGENTS.md`)

- Active `standing_rule` and `preference` items are rendered into a compact static Markdown file (`rules/AGENTS.md` under `$PLUGIN_ROOT`, or `~/.eling/AGENTS.md` by default).
- Strictly bounded to **180 lines** and **20,000 bytes** (`src/retrieval/render.rs`) to guarantee prefix-cache reuse and prevent prompt bloat.
- Written atomically using a temporary file in the target directory followed by rename (`sync_standing_rules_file`).
- Because coding agents load `AGENTS.md` at the top of the prompt, `PreInvocation` hooks omit `[STANDING RULES & ACTIVE PREFERENCES]` from per-turn injected context blocks, while CLI `eling recall` and MCP `memory_search` include them.

---

### Optional Shared Server

`eling serve` puts an HTTP API in front of the same store, and the CLI and hooks become clients when `ELING_SERVER_URL` is set. The server opens one SQLite connection for each request and runs sleep in a background thread. The local mode does not use a server or a daemon. See [Shared Server & Docker](server.md).

---

## 2. Core Runtime Invariants

Eling enforces six non-negotiable invariants across CLI, hooks, MCP, the HTTP server, and sleep workers:

1. **Mandatory Scope Pre-Filtering**: Every FTS5, vector, entity-graph, timeline, and literal-grep query filters `scope_uri` in SQL **before** scoring or ranking, preventing cross-space memory leakage.
2. **Zero-LLM Write Path**: Capturing raw turns and tool receipts (`ingest`, `Stop`, `PostToolUse`) never makes blocking LLM calls and never drops raw text.
3. **Verifier-Gated Promotions & Anti-Poisoning**: `procedural_skill` anywhere — and `standing_rule` / `semantic_fact` in shared spaces — require `tool_verified` or `user_confirmed` verification. Prompt-injection payloads are rejected on write or quarantined during sleep with a trust penalty.
4. **No Silent Overwrites Across Authors**: Conflicting claims are scored by Deterministic CRT (`recency + verification evidence + author domain trust`). Ties within `|Δscore| < 0.12` are preserved as `CONTESTED` and surfaced with full provenance instead of last-write-wins overwrites.
5. **Lineage Integrity & True Unlearning**: Deleting or superseding a source event automatically repairs or removes dependent `L1` items, FTS5 rows, vectors, chunk vectors, and graph links so forgotten facts cannot resurface.
6. **Fail-Open External Providers**: All embedding, sleep LLM, and Decisions API calls obey strict timeout budgets and degrade cleanly to local FTS5 / heuristic pipelines if a remote endpoint is offline or slow.

---

## 3. Storage Engine & SQLite Schema

Eling opens a single SQLite database (`MemoryStore::open`, default `~/.eling/memory.db`) using the bundled SQLite engine and applies these connection settings on startup (`src/store/mod.rs`):

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
```

### Schema Overview (`src/store/schema.rs`)

| Table / Virtual Table | Role | Key Columns & Indexes |
|---|---|---|
| `memory_events` | Immutable `L0` verbatim ledger | `seq_no` (PK), `id` (UNIQUE), `session_id`, `scope_uri`, `author_id`, `actor_role`, `content_raw`, `occurred_at`, `ingested_at`, `sha256`, `verification_status`, `consolidated_at`, `token_estimate`, `idempotency_key` (UNIQUE). Indexes: `(scope_uri, occurred_at)`, `(consolidated_at, seq_no)`, `(author_id, scope_uri)`. |
| `memory_items` | Curated `L1` knowledge records | `id` (PK), `item_type`, `scope_uri`, `author_id`, `content`, `source_event_ids` (JSON array), `valid_from`, `valid_to`, `status`, `supersedes_id`, `confidence`, `reinforcement_count`, `last_accessed_at`, `created_at`, `verification_status`. Indexes: `(scope_uri, status, item_type)`, `(author_id, scope_uri)`. |
| `memory_entities` | Extracted named entities | `id` (PK), `name`, `entity_type`, `scope_uri`, `created_at`. `UNIQUE (name, scope_uri)`. |
| `memory_links` | Directed micro-graph edges | `id` (PK), `source_id`, `target_id`, `relation` (`mentions`, `supersedes`, `depends_on`, `contradicts`), `scope_uri`, `created_at`. Indexes on `source_id` and `target_id`. |
| `fts_memories` | FTS5 document-level full-text index | `record_id`, `record_kind`, `scope_uri` (all `UNINDEXED`), `content` (`tokenize = 'porter unicode61'`). |
| `fts_chunks` | FTS5 chunk-level index for long/dialogue events | `record_id`, `chunk_index`, `record_kind`, `scope_uri`, `is_user_chunk` (all `UNINDEXED`), `content` (`tokenize = 'porter unicode61'`). |
| `memory_vectors` | L2-normalized document embeddings (`f32` LE blob) | `record_id` (PK), `record_kind`, `scope_uri`, `model_name`, `dims`, `vector` (BLOB), `updated_at`. Index on `scope_uri`. |
| `memory_chunk_vectors` | Chunk-level embeddings for multi-turn/long events | `(record_id, chunk_index)` (PK), `record_kind`, `scope_uri`, `model_name`, `dims`, `vector` (BLOB), `is_user_chunk`, `updated_at`. Index on `scope_uri`. |
| `conversation_injections` | Per-conversation Delta Injection ledger | `(conversation_id, record_id)` (PK), `injected_at`. |
| `transcript_cursors` | Incremental JSONL transcript byte offsets | `transcript_path` (PK), `byte_offset`, `updated_at`. |
| `sleep_leases` | Cross-process PID + TTL lease lock | `lease_key` (PK), `owner_pid`, `acquired_at`, `expires_at`. |
| `author_trust` | Per-author per-domain trust scores | `(author_id, domain)` (PK), `trust_score` (default `0.5`), `verified_count`, `failure_count`, `updated_at`. |

### Automatic Forward Migration

On every `MemoryStore::open`, `migrate_schema` checks existing columns via `PRAGMA table_info(...)` and idempotently backfills schema upgrades (such as adding `actor_role` to `memory_events`, adding `author_id` to `memory_items`, and creating author indexes) without requiring manual migration scripts.

---

## 4. Codebase Module Map

Eling is organized into pipeline-oriented modules under `src/`:

```text
src/
├── main.rs                    # Clap CLI entry point and subcommand routing
├── lib.rs                     # Public library crate exports
├── cli/                       # Clap arguments, dispatch, and subcommand handlers
│   ├── args.rs, dispatch.rs   # Command definitions and routing (local or remote)
│   ├── memory.rs, ops.rs      # Memory commands, hooks, MCP, serve, and space setup
│   ├── remote.rs              # Remote mode for commands and hooks
│   ├── review.rs, redact.rs, status.rs
│   └── embed/, integrations/, update/
├── core/                      # Pure domain types, config resolution, governance, chunking
│   ├── config.rs              # Global (~/.eling/config.json) & workspace (.eling.json) context resolver
│   ├── domain/                # ScopeUri, MemoryEvent, MemoryItem, RecallQuery, vector math
│   ├── error.rs               # ElingError and Result alias
│   ├── fast_path.rs           # EN + ID remember/forget directive parser, execution, atomic AGENTS.md sync
│   ├── governance.rs          # Deterministic CRT, trust decay, verifier gating, anti-poisoning detector
│   ├── redact/                # Write-path secret scanner and masking
│   ├── similarity.rs          # Bilingual stopword tokenizer and Jaccard supersede matching
│   └── chunking/              # Dialogue-aware splitting & FTS date token formatting
├── store/                     # SQLite persistence & low-level scoped search
│   ├── mod.rs                 # MemoryStore open/init, SQLite PRAGMAs, multi-scope SQL clauses
│   ├── schema.rs              # DDL for all 12 tables/virtual tables and forward migrations
│   ├── events.rs              # L0 append, idempotency, timeline, recent turns, pruning
│   ├── items/                 # L1 CRUD, supersedes chains, contested marking, lineage repair, decay
│   ├── curation/              # Manual review store ops (list, inspect, approve, edit, reject, resolve)
│   ├── redact.rs              # Scrub of secrets in stored records
│   ├── forget.rs              # Transactional hard-scrub unlearning and orphan entity cleanup
│   ├── trust.rs               # Per-author domain trust persistence & poisoning quarantine
│   ├── state.rs               # Delta injection tracking, transcript cursors, PID+TTL leases
│   ├── migrate/               # Read-only legacy DB importer & scope summary listing
│   └── search/                # FTS5 queries, safe query sanitizer, vector blob store/index, 1-2 hop graph
├── retrieval/                 # Read-path hybrid scoring & deterministic rendering
│   ├── mod.rs                 # HybridRetriever orchestration (recall & recall_and_record_delta)
│   ├── gather.rs              # Multi-channel signal collection (FTS, dense, entity, SQE, literal)
│   ├── channels.rs            # Rank decay, dense/lexical channel normalization, pool IDF
│   ├── expand.rs              # Identifier splitting, bilingual synonyms, token coverage
│   ├── prf.rs                 # Pseudo-Relevance Feedback & semantic cluster expansion
│   ├── temporal/              # Temporal intent parser & alignment scorer
│   ├── scoring/               # Candidate hydration, scoring fusion, near-dedupe, slot packing
│   ├── focus.rs               # Dialogue-aware focused context packing
│   └── render.rs              # Deterministic prompt blocks & bounded AGENTS.md renderer
├── sleep/                     # Off-path one-shot consolidation worker
│   ├── mod.rs                 # Lease-guarded SleepConsolidator entry point
│   ├── pipeline.rs            # Batch consolidation stages
│   ├── conflict.rs            # CRT and Decisions API conflict handling
│   ├── backfill.rs            # Vector backfill and re-embedding
│   ├── heuristic/             # Zero-API admission gate, ISO-8601 relative date anchoring, classifier
│   └── curation/              # RSPM failure clustering/pruning, MemFolder folding, semantic dedup, decay
├── http/                      # External HTTP providers (all fail-open)
│   ├── mod.rs                 # Shared ureq HTTP client helpers
│   ├── embedder/              # Ollama, OpenAI-compatible, optional local-onnx, and Noop embedders
│   ├── llm/                   # Gemini & OpenAI-compatible sleep extraction and cluster folding
│   └── decision/              # System One Decisions API (heuristic, gemini, jev, generic http)
├── hooks/                     # Coding-agent lifecycle hooks
│   ├── handlers.rs            # SessionStart, PreInvocation, Stop, PostToolUse handlers
│   ├── hermes.rs              # Hermes turn ingestion
│   ├── receipts.rs            # Verified command and tool failure receipts
│   ├── adapter/               # Harness stdin/stdout normalizers (Antigravity, Codex, Cursor, Hermes)
│   ├── transcript.rs          # Incremental JSONL transcript reader & XML wrapper sanitizer
│   └── process.rs             # Detached one-shot sleep spawner & cross-platform PID liveness
├── server/                    # Optional HTTP server (`eling serve`)
│   ├── mod.rs                 # Listener and connection threads
│   ├── http.rs                # HTTP parsing, timeouts, and size limits
│   ├── routes.rs              # Authentication, routing, and endpoint handlers
│   ├── api.rs                 # Request and response types shared with the client
│   └── state.rs               # Token check, store access, in-process sleep
├── remote/                    # HTTP client for remote CLI mode and hooks
└── mcp/                       # Stdio JSON-RPC 2.0 MCP Server (deprecated)
    ├── protocol.rs            # Protocol handler (initialize, ping, tools/list, tools/call)
    ├── tools.rs               # JSON schemas for all 8 MCP tools
    └── query.rs, mutate.rs, review.rs
```

---

## Next Steps

- Deep-dive into scoring formulas and sleep stages: **[Retrieval & Sleep Pipeline](retrieval-and-sleep.md)**
- Learn how team spaces, trust, and CRT work: **[Spaces, Provenance & Governance](spaces-and-governance.md)**
