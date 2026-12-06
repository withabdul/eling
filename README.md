# eling

Local-first, low-infra high-recall AI memory engine and native Antigravity plugin written in Rust.

## Core Architecture

- **Zero-LLM Write Path (`L0`)**: Immutable verbatim SQLite (`WAL`) event ledger with monotonic `seq_no`, ISO-8601 `occurred_at`, SHA-256 hashes, `scope_uri`, and `verification_status`.
- **Hybrid Local Recall + RRF**: Combines SQLite `FTS5` BM25, zero-alloc local dense vectors (EmbeddingGemma 2 via Ollama/OpenAI-compatible endpoint or optional `--features local-onnx`), and 1-to-2-hop entity graph traversal (`memory_entities` + `memory_links`) with Reciprocal Rank Fusion ($k=60$), Selective Query Expansion (SQE), literal `grep` symbol fallback (*GrepMem*), read-time near-duplicate curation, mandatory `scope_uri` pre-filtering, and temporal `as_of` support.
- **Presentation Engineering + Delta Injection**: Renders static `[STANDING RULES]` in `rules/AGENTS.md` (<180 lines, <20 KB) for prefix caching, injects only newly relevant evidence per `conversationId` in `PreInvocation`, sorts evidence chronologically ascending, optionally appends `[RECENT RAW TURNS]`, surfaces `CONTESTED` claims explicitly, and appends an abstention guardrail.
- **Fast-Path Directives (EN + ID)**: Immediate rule capture (`remember/always/never/ingat/selalu/jangan`) and complete hard-scrub unlearning (`forget/delete/lupakan/hapus`) across `memory_events`, `memory_items` (including lineage repair), `FTS5`, vectors, links, and `rules/AGENTS.md`.
- **Ephemeral One-Shot Sleep Consolidator**: Detached worker guarded by a SQLite TTL+PID lease lock that processes unconsolidated events, anchors relative dates to ISO-8601, enforces verifier-gated `procedural_skill` promotion, clusters and prunes repeated tool failure loops (*RSPM*), folds same-day related episodic notes (*MemFolder*), decays stale unreinforced items, links `supersedes_id`, repairs stale descendants, backfills embeddings, syncs `rules/AGENTS.md`, and exits `0`.
- **Escape-Hatch MCP Server**: Minimal stdio JSON-RPC 2.0 server exposing `memory_search`, `memory_timeline`, `memory_grep`, and `memory_forget`.

## Configuration (Environment Variables)

| Variable | Default | Description |
|---|---|---|
| `ELING_DB_PATH` | `$PLUGIN_DATA/memory.db` or `./eling.db` | SQLite database path |
| `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md` | Auto-generated standing rules file |
| `ELING_SCOPE_URI` | Auto-derived `user:me/proj:<cwd>` | Scope URI override |
| `ELING_EMBED_PROVIDER` | `none` | `ollama`, `openai`, `onnx` (with `local-onnx` feature), or `none` |
| `ELING_EMBED_MODEL` | `embeddinggemma-2` | Embedding model name |
| `ELING_EMBED_URL` | `http://127.0.0.1:11434` | Ollama or OpenAI-compatible base URL |
| `ELING_EMBED_API_KEY` | unset | Optional Bearer token for OpenAI-compatible embedding endpoints |
| `ELING_EMBED_DIMS` | unset (full) | Optional Matryoshka truncation (e.g. `256`, `512`, `768`) |
| `ELING_EMBED_TIMEOUT_MS` | `150` (hook) | Fail-open timeout budget for embeddings |
| `ELING_LLM_PROVIDER` | `heuristic` | `gemini`, `openai`, or `heuristic` (zero-API fallback) |
| `ELING_LLM_MODEL` | `gemini-2.5-flash-lite` / `gpt-4o-mini` | Sleep consolidator model |
| `ELING_LLM_URL` | Provider API base URL | Optional OpenAI-compatible or Gemini API base URL override |
| `ELING_LLM_API_KEY` | unset (falls back to `GEMINI_API_KEY` / `OPENAI_API_KEY`) | API key for sleep consolidator |
| `ELING_LLM_TIMEOUT_MS` | `20000` | Request timeout budget (ms) for sleep consolidation LLM calls |
| `ELING_SLEEP_WATERMARK_TOKENS` | `15000` | Unconsolidated token threshold to trigger detached sleep |

## Module Layout

- `src/core/`: domain types, error definitions, bilingual Jaccard supersede matching, and fast-path directives
- `src/store/`: SQLite persistence (`schema`, `events`, `items`, `search`, `forget`, `state`)
- `src/retrieval/`: hybrid FTS5 + dense vector + entity graph RRF retriever, selective query expansion (`expand`), and prompt/markdown renderers
- `src/http/`: shared HTTP agent helpers, embedding clients (`ollama`, `openai`, optional `local-onnx`), and LLM consolidation clients
- `src/sleep/`: lease-guarded sleep consolidator orchestrator, RSPM/folding/decay curation (`curation`), and heuristic extractor
- `src/hooks/`: Antigravity lifecycle hooks, transcript delta ingestion, and cross-platform PID liveness
- `src/mcp/`: stdio JSON-RPC 2.0 MCP server and tool schemas

## CI/CD & Antigravity Plugin Installation

1. Push this repository to GitHub — `.github/workflows/ci.yml` runs `cargo fmt --check`, Clippy (`-D warnings`), unit/integration tests, and the mini evaluation harness across Linux, Windows, and macOS.
2. Tag a release (e.g. `git tag v0.1.1 && git push --tags`) or trigger `Release` manually in GitHub Actions to build platform binaries and packaged plugin archives (`eling-<target>.zip` / `.tar.gz`).
3. Extract the packaged `eling/` directory directly into `~/.gemini/config/plugins/eling/`.
