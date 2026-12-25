# Retrieval & Sleep Pipeline

This page explains the internals of search and background cleanup. You do not need it to use Eling.

- **Recall:** Eling searches in several ways, combines the scores, removes duplicates, and shows the results in time order.
- **Sleep:** a short background job turns raw history into clean, dated, searchable items.
- **Forget:** one database transaction removes all matching records. A curated item that does not match the topic stays when it also has another source.

This document explains how Eling retrieves context at query time (`src/retrieval/`) and how its off-path one-shot worker consolidates, curates, and indexes memory while idle (`src/sleep/`).

---

## 1. Hybrid Recall Pipeline (`HybridRetriever`)

Every `eling recall`, MCP `memory_search`, and `PreInvocation` hook runs the same multi-stage pipeline in `HybridRetriever::recall`.

```mermaid
flowchart LR
    Q["RecallQuery\n(read_scopes, author, as_of)"] --> G["1. Gather Signals\nFTS5 Doc/Chunk/Phrase\nDense Doc/Chunk\n1-2 Hop Entity Graph\nSQE • Literal Grep"]
    G --> N["2. Channel Normalization\nDense + Lexical + Entity\n(Magnitude + Rank Decay k=20)"]
    N --> H["3. Hydrate & Filter\nScope • Author • as_of\nDelta Injection Skip"]
    H --> S["4. Fuse & Boost\nWeighted Hybrid + IDF Coverage\nTemporal Intent\nPRF & Semantic Cluster"]
    S --> P["5. Dedupe & Pack\nNear-Dedupe (Jaccard>=0.72)\nRaw Slots vs Distilled Notes\nChronological Sort"]
    P --> R["6. Render Context Blocks\nDeterministic Sections +\nVerification Guardrail"]
```

### Stage 1: Signal Gathering (`src/retrieval/gather.rs`)

All queries pre-filter by `effective_scopes()` (`read_scopes`, falling back to `scope_uri`) with a candidate pool of `max(limit * 6, 60)`.

1. **First-Person Query Detection**: Queries containing first-person pronouns (`I`, `my`, `me`, `saya`, `aku`, `gw`, `gue`, `gua`) without assistant cues (`you recommended`, `kamu sarankan`, etc.) set `prefer_user_chunks = true`, prioritizing user-authored chunks in multi-turn sessions.
2. **Lexical FTS5 Paths** (`fts_memories` + `fts_chunks`):
   - Document-level BM25 (`fts_doc`)
   - Chunk-level BM25 (`fts_chunk_max` and `fts_chunk_top2`)
   - Exact/quoted phrase matching (`fts_phrase`)
3. **Dense Semantic Paths** (`memory_vectors` + `memory_chunk_vectors`):
   - If an embedder is configured and responds within `ELING_EMBED_TIMEOUT_MS`, Eling embeds the query (automatically applying `task: search result | query: ...` for EmbeddingGemma models), loads the scoped `ScopedVectorIndex` matching the query dimension, and computes zero-allocation dot products against L2-normalized document and chunk vectors.
4. **Entity Micro-Graph (`memory_entities` + `memory_links`)**:
   - Performs 1-to-2-hop graph traversal over entity mentions matching query terms (`search_by_entities_multi`).
5. **Selective Query Expansion (SQE)**:
   - Triggers when lexical hits are sparse (zero lexical hits, or fewer than 3 hits in FTS-only mode). Splits identifiers (`camelCase`, `snake_case`) and expands bilingual EN/ID synonyms to recover vocabulary mismatches (`src/retrieval/expand.rs`).
6. **Exact Literal Grep Fallback**:
   - Triggers when both FTS document and chunk queries return zero hits and query length is `>= 3` characters. Runs exact case-insensitive substring/glob matching (`grep_literal_multi`) to catch error codes, file paths, and punctuation-heavy tokens.

### Stage 2: Channel Normalization (`src/retrieval/channels.rs`)

Each raw channel is normalized to `[0, 1]` using a blend of relative magnitude and smooth rank decay (`RANK_K = 20.0`, `rank_decay(rank) = 21 / (21 + rank)`):

- **Dense channel**: Combines chunk and document scores (`0.72 * chunk_max + 0.18 * chunk_top2 + 0.10 * doc` when both exist), then blends `0.72 * magnitude + 0.28 * rank_decay`.
- **Lexical channel**: Combines normalized FTS doc, chunk (`0.78 * max + 0.22 * top2`), and phrase scores (`0.55 * chunk + 0.33 * doc + 0.12 * phrase` for `RawEvent`), with `max` floors for SQE (`0.65 * sqe`) and literal matches (`0.75 * literal`).
- **Entity channel**: Max-normalized to `[0, 1]`.

### Stage 3: Candidate Hydration & Time-Travel (`src/retrieval/scoring/`)

- **Delta Injection Skip**: When `conversation_id` is set, already-injected record IDs (and curated items whose `source_event_ids` were all already injected) are skipped.
- **Author Filter**: Drops records not matching `author_filter` when specified.
- **Point-in-Time (`--as-of`)**:
  - Without `as_of`: returns only `active` and `contested` items (never `superseded` or `deleted`).
  - With `as_of`: returns any non-deleted item where `valid_from <= as_of` and (`valid_to IS NULL` or `valid_to > as_of`), plus raw events with `occurred_at <= as_of`.
- Tracks `superseded_source_events` so superseded raw source turns do not resurface alongside the newer superseding item.

### Stage 4: Score Fusion, Temporal Alignment & PRF

- **Base Hybrid Fusion**:
  - With dense vectors: `0.64 * dense + 0.20 * lexical + 0.08 * idf_coverage + 0.08 * sqrt(dense * lexical)`
  - FTS-only (zero-embedding): `0.72 * lexical + 0.28 * idf_coverage`
- **Additional Signals**:
  - Entity graph boost: `+0.30 * entity_channel`.
  - Verification boost: `+0.015` for `tool_verified` or `user_confirmed` records.
  - Exact substring boost: `+0.03` when the full query (`len >= 4`) appears verbatim.
- **Temporal Intent Boost (`src/retrieval/temporal/`)**:
  - Parses explicit date ranges, relative windows, and ordering cues from the query relative to `reference_time` / `as_of` / `now`, adding a score-gated boost (`0.14` for range filters, `0.08` for explicit windows, `0.04` for softer temporal cues).
- **Pseudo-Relevance Feedback (PRF) & Semantic Cluster Expansion (`src/retrieval/prf.rs`)**:
  - For non-recommendation dense queries with `>= 3` active candidates, computes PRF (`+0.08 * prf`) and semantic cluster alignment (`+0.25 * cluster` gated on dense/lexical/cluster thresholds) to lift multi-session evidence.

### Stage 5: Read-Time Curation, Deduplication & Packing

1. Sorts active candidates descending by score.
2. Suppresses raw source events already replaced by an active superseding item in the result set.
3. Deduplicates exact normalized text and near-duplicates (Jaccard similarity `>= 0.72` on meaningful tokens within the same session; distinct sessions are preserved for multi-session recall).
4. Splits top `limit` results into `raw_evidence` (up to `raw_slot_limit`, default `4`, or `3` in `PreInvocation`) and `distilled_notes`.
5. Sorts `raw_evidence`, `distilled_notes`, and `contested_items` **ascending by ISO-8601 timestamp** so LLMs read facts in chronological order.
6. Optionally appends up to `recent_turns_limit` non-duplicate recent raw turns.
7. When called via `recall_and_record_delta` (used by `PreInvocation`), records `new_injected_ids` in `conversation_injections` and increments access metadata (`touch_items`) so frequently used items resist decay.

### Stage 6: Deterministic Context Rendering (`src/retrieval/render.rs`)

`render_context_blocks` always emits sections in this fixed order:

1. `[STANDING RULES & ACTIVE PREFERENCES]` *(omitted by `PreInvocation` hooks because `AGENTS.md` is already loaded at prompt prefix; included by CLI `recall` and MCP `memory_search`)*
2. `[RETRIEVED EVIDENCE — CHRONOLOGICAL]` (`[RAW | timestamp | author | space | verification]` and `[ITEM | type | timestamp | author | space | verification]`)
3. `[CONTESTED CLAIMS — VERIFY PROVENANCE]` *(present whenever conflicting `contested` items match)*
4. `[RECENT RAW TURNS]` *(present when `recent_turns_limit > 0`)*
5. `[VERIFICATION & ABSTENTION GUARDRAIL]` *(instructs the model to prefer the latest ISO-8601 timestamp, surface both sides of `CONTESTED` claims, and abstain when evidence is missing)*

#### Focused Context (`src/retrieval/focus.rs`)

By default, long dialogue records (`>= 1,200` characters) are shortened before rendering: all `User:` turns stay (spaces and line breaks can change), and only the 8 most query-relevant `Assistant:` turns stay. The selection is deterministic and does not call an LLM. Other records do not change. Use `eling recall --full` or `ELING_CONTEXT_FOCUS=0` to disable it. For hooks in remote mode, set the variable on the server.

---

## 2. One-Shot Sleep Consolidation (`SleepConsolidator`)

In local mode, Eling does **not** run a persistent daemon. (The optional [`eling serve`](server.md) process runs the same cycle in a background thread.) Instead, `SleepConsolidator::run_once` runs as an ephemeral detached process (triggered on `SessionStart` when unconsolidated tokens `> 0`, on `Stop` when unconsolidated tokens `>= ELING_SLEEP_WATERMARK_TOKENS` [default `15,000`], or manually via `eling sleep` / `memory_sleep`), completes one bounded cycle, and exits immediately.

### Concurrency Guard (PID + TTL Lease)

Before doing work, the worker attempts to acquire the `sleep_consolidator` row in `sleep_leases` (`lease_ttl_secs = 180`). If another live PID holds an unexpired lease, the worker exits immediately with `acquired_lease: false`. Stale leases from crashed processes are reclaimed automatically via cross-platform PID liveness checks (`src/hooks/process.rs`).

### Consolidation Stages (`src/sleep/mod.rs`)

| Order | Stage | Details |
|---|---|---|
| **1** | **Fetch Unconsolidated Batch** | Reads up to `batch_limit` (default `100`, MCP max `500`) unconsolidated `L0` events ordered by `seq_no`. |
| **2** | **Admission Gate & Anti-Poisoning** | Skips `tool_error` events and routine tool receipts. In `heuristic` mode, runs `passes_admission_gate`; when a remote Decisions API is configured, runs `assess_event_for_sleep` (quarantining prompt-injection events and penalizing author trust). |
| **3** | **Item Extraction** | Runs `ELING_LLM_PROVIDER` (`heuristic` zero-API classifier with ISO-8601 relative date anchoring, or `gemini` / `openai` structured JSON extraction with automatic fallback to `heuristic`). |
| **4** | **Governance, CRT & Lineage** | Enforces verifier-gated shared writes (downgrading unverified restricted types to `episodic_note`), blocks poisoning payloads, checks exact duplicates, resolves overlaps via Deterministic CRT (+ optional Decisions API `assess_conflict`), links `supersedes_id` or `CONTESTED`, repairs stale descendants, and links extracted entities (`memory_entities` / `memory_links`). Marks batch events `consolidated_at = now`. |
| **5** | **RSPM Tool Failure Clustering** | `cluster_and_prune_tool_failures` groups repeated `tool_error` events per scope (Jaccard `>= 0.45`, cluster size `>= 2`), distills a `tool_verified` `procedural_skill` (`"Avoid repeated failure (Nx): ..."`), and prunes older duplicate failure rows. |
| **6** | **Noise Pruning** | `prune_noisy_episodic_notes` purges unverified non-salient episodic notes and routine tool receipts (preserving `user_confirmed` and `tool_verified` items). |
| **7** | **MemFolder Day-Folding** | `fold_episodic_notes_with_options` groups same-day `episodic_note` items within the same scope by shared entity, lexical overlap (`>= 0.40`), or semantic similarity (`>= 0.82` when `semantic_dedup` is enabled) into a single `[Folded N notes on YYYY-MM-DD]` item (using LLM summarization if `--llm-fold` / `ELING_SLEEP_LLM_FOLD=true`), superseding the originals while preserving merged `source_event_ids`. |
| **8** | **Stale Item Decay** | `apply_decay` decays unaccessed items older than `30` days (`decay_factor = 0.85`) and archives items falling below `confidence < 0.35`. |
| **9** | **Poisoning Quarantine Sweep** | `quarantine_poisoned_items` scans up to 200 items for poisoning patterns and quarantines matches. |
| **10** | **Vector Backfill / Re-Embed** | If `--reembed` is set, clears all existing vectors first. Backfills up to `128` unembedded records (`10,000` when `--reembed` is set) in batches of `8`, including dialogue-aware chunk vectors for `RawEvent` records (`title: ... | text: ...` for EmbeddingGemma). Stops early after 2 consecutive failed batches. |
| **11** | **Opt-In Semantic Dedup** | When `--semantic-dedup` / `ELING_SLEEP_SEMANTIC_DEDUP=true` is enabled, deduplicates active items of the same type and scope with cosine similarity `>= ELING_SLEEP_SEMANTIC_DEDUP_THRESHOLD` (default `0.88`), keeping the higher-verified/more-reinforced item and merging `source_event_ids`. |
| **12** | **Static Rules Sync** | Atomically regenerates `rules/AGENTS.md` from active standing rules and preferences. |

---

## 3. System One Decisions API (`src/http/decision/`)

Eling includes a structured decision abstraction (`DecisionQuestion::Noul`, `Choice`, `Score`) with four providers (`heuristic` default, `gemini`, `jev`, `http`), always failing open to `heuristic` on timeout (`ELING_DECISION_TIMEOUT_MS`, default `5000 ms`) or error:

1. **Sleep Event Assessment (`assess_event_for_sleep`)**: Evaluates `admit` (Noul), `salience` (4-level Score), `item_type` (Choice including `drop`), and `poisoning` (Noul) during sleep consolidation.
2. **Conflict Assessment (`assess_conflict`)**: Evaluates overlapping claims (`supersede`, `keep_existing`, `contested`, `unrelated`) and `is_poisoning`, merged safely with Deterministic CRT guardrails so same-author `user_confirmed` updates are never silently blocked and unverified cross-author overwrites stay protected.
3. **Opt-In `PreInvocation` Filter/Reranker (`ELING_DECISION_PREINVOCATION_FILTER=true`)**: Evaluates up to 12 retrieved candidates for direct query relevance (`rel_i`), dropping low-probability matches (`prob < 0.35 && conf >= 0.65`) and blending `0.65 * score + 0.35 * prob`.

---

## 4. Transactional Hard-Scrub Unlearning (`store.forget_matching`)

When triggered via `eling forget`, MCP `memory_forget`, or chat fast-path (`Forget ...` / `Lupakan ...`), Eling executes a single SQLite transaction that:

1. Identifies matching `memory_events` and `memory_items` within the target `scope_uri` (via FTS5 + literal match).
2. Deletes matching events from `memory_events`, `fts_memories`, `fts_chunks`, `memory_vectors`, `memory_chunk_vectors`, and `memory_links`.
3. Inspects every `memory_item` referencing deleted event IDs in `source_event_ids`:
   - If **all** source events were deleted, deletes the dependent item and its FTS5/vector/link rows.
   - If **some** source events remain, strips deleted IDs from `source_event_ids` (`repaired_items`).
4. Cleans up orphaned entities in `memory_entities` with no remaining links.
5. Regenerates `AGENTS.md` immediately so forgotten rules vanish from the prompt prefix on the very next turn.
