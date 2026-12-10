# eling

[![CI](https://github.com/withabdul/eling/actions/workflows/ci.yml/badge.svg)](https://github.com/withabdul/eling/actions/workflows/ci.yml)
[![LongMemEval CI](https://github.com/withabdul/eling/actions/workflows/benchmark.yml/badge.svg)](https://github.com/withabdul/eling/actions/workflows/benchmark.yml)
[![LongMemEval E2E CI](https://github.com/withabdul/eling/actions/workflows/e2e-benchmark.yml/badge.svg)](https://github.com/withabdul/eling/actions/workflows/e2e-benchmark.yml)
[![LoCoMo CI](https://github.com/withabdul/eling/actions/workflows/locomo-benchmark.yml/badge.svg)](https://github.com/withabdul/eling/actions/workflows/locomo-benchmark.yml)
[![Release](https://img.shields.io/github/v/release/withabdul/eling?label=release)](https://github.com/withabdul/eling/releases)
[![Rust](https://img.shields.io/badge/rust-1.85%2B-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![LongMemEval-S R@5](https://img.shields.io/badge/LongMemEval--S%20R%405-99.6%25%20%280--LLM%29-brightgreen)](docs/benchmarks/longmemeval/RESULTS.md)
[![LongMemEval-S E2E QA](https://img.shields.io/badge/LongMemEval--S%20E2E%20QA-92.2%25-brightgreen)](docs/benchmarks/longmemeval/E2E_RESULTS.md)
[![LoCoMo R@10](https://img.shields.io/badge/LoCoMo%20Blind%20R%4010-97.7%25%20%280--LLM%29-brightgreen)](docs/benchmarks/locomo/RESULTS.md)

> **Local-first, high-recall long-term memory engine for AI coding agents (Antigravity, Codex CLI, Cursor, OpenCode, and any MCP client) — built in Rust as a single SQLite-backed binary.**

*Eling* (Javanese for *"to remember / stay mindful"*) gives personal AI assistants and coding agents reliable long-term memory without cloud lock-in, heavy vector databases, or expensive per-message LLM write calls.

> **Full Documentation:** Browse the complete guides in **[`docs/README.md`](docs/README.md)** — [Getting Started](docs/getting-started.md) · [Architecture](docs/architecture.md) · [Retrieval & Sleep](docs/retrieval-and-sleep.md) · [Spaces & Governance](docs/spaces-and-governance.md) · [CLI & MCP](docs/cli-and-mcp.md) · [Integrations](docs/integrations.md) · [Configuration](docs/configuration.md) · [Development](docs/development.md).

---

## Why `eling` Exists (For Humans)

Most AI memory tools either dump raw chat logs into prompts (burning tokens and burying important rules) or call an LLM on every message to summarize facts (slow, expensive, and lossy).

`eling` uses a **Split-Plane Architecture** grounded in 2025–2026 memory research:

1. **Never lose raw facts (`$0` write cost):** Every turn and verified tool receipt is stored verbatim in a local SQLite (`WAL`) database with an ISO-8601 timestamp and SHA-256 hash — zero LLM calls on the write path.
2. **Remember rules where models actually obey them:** Standing rules and user preferences are rendered into a compact static block (`rules/AGENTS.md`, <180 lines / <20 KB) placed at the top of the prompt for high compliance and prompt-cache reuse.
3. **Recall from 3 complementary paths:** Full-text BM25 (`FTS5`), local dense embeddings (`EmbeddingGemma 2` via Ollama/OpenAI-compatible API or optional local ONNX), and 1-to-2-hop entity graph traversal — fused with Reciprocal Rank Fusion (`k=20`), Selective Query Expansion (SQE), and exact literal `grep` fallback for code symbols and error codes.
4. **Consolidate while idle (One-Shot Sleep):** An ephemeral detached background worker runs under a PID+TTL lease lock to anchor relative dates to ISO-8601, cluster and prune repeated tool failures, fold same-day related episodic notes, decay unused stale items, backfill embeddings, and exit immediately.
5. **Truly forget on command:** Saying *"Forget X"* or *"Lupakan X"* permanently scrubs matching raw events, derived items (with lineage repair), FTS5 rows, vectors, graph links, and `rules/AGENTS.md`.

---

## Features

| Category | Features |
|---|---|
| **Core & Privacy** | Local-First & Private · Offline-Ready & Zero Write Cost · Lightweight & Zero-Daemon |
| **Memory & Recall** | Persistent Rules & Preferences · Natural Chat Memory (EN & ID) · High-Accuracy Recall · Time-Travel Recall |
| **Cleanup & Control** | Automatic Background Cleanup · True, Permanent Forgetting · Full Human Control |
| **Multi-Agent, Teams & Safety** | Cross-Agent Shared Memory · Project Isolation & Team Spaces · Conflict Detection & Provenance · Memory Safety & Anti-Poisoning |

<details>
<summary><strong>View detailed feature breakdown</strong></summary>

### Core & Privacy

| Feature | What It Does |
|---|---|
| **Local-First & Private** | Keeps all memories on your own machine in a single local database — no cloud account, external server, or vendor lock-in required. |
| **Offline-Ready & Zero Write Cost** | Saves conversations and outcomes instantly without calling an AI model, avoiding extra API fees and slowdowns. |
| **Lightweight & Zero-Daemon** | Runs as a single lightweight app with one-command setup and built-in updates — no Docker containers, heavy databases, or always-on background services to manage. |

### Memory & Recall

| Feature | What It Does |
|---|---|
| **Persistent Rules & Preferences** | Automatically keeps your coding rules and personal preferences pinned where your AI assistant reliably sees and follows them. |
| **Natural Chat Memory (EN & ID)** | Tell your assistant to remember, prefer, or forget something directly in normal English or Indonesian conversation. |
| **High-Accuracy Recall** | Finds both broad past discussions and exact details like error codes, file paths, or project decisions — even across long timelines. |
| **Time-Travel Recall** | Lets you look up what was true at an earlier date without newer changes clouding past context. |

### Cleanup & Control

| Feature | What It Does |
|---|---|
| **Automatic Background Cleanup** | Quietly organizes memories while you are idle: turns vague dates like *"yesterday"* into exact dates, groups related notes, removes repeated noise, and fades stale clutter. |
| **True, Permanent Forgetting** | Completely erases a topic or sensitive detail across history, search indexes, and saved rules so deleted information never resurfaces. |
| **Full Human Control** | Review, edit, approve, or discard saved memories and resolve conflicting notes whenever you want to curate what stays. |

### Multi-Agent, Teams & Safety

| Feature | What It Does |
|---|---|
| **Cross-Agent Shared Memory** | Shares one unified memory across Antigravity, Codex CLI, Cursor, and OpenCode so switching tools does not reset what your assistant knows. |
| **Project Isolation & Team Spaces** | Keeps memories separated per project by default, while letting teams share curated project knowledge without mixing in private personal notes. |
| **Conflict Detection & Provenance** | Tracks who recorded each fact and when. If two memories disagree, both sides are shown clearly instead of silently overwriting one with the other. |
| **Memory Safety & Anti-Poisoning** | Protects shared knowledge from bad or injected instructions by verifying critical rules and team facts before they take effect. |

</details>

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

    Query["Query / PreInvocation Hook"] --> RRF["3-Path Hybrid Recall + RRF (k=20)\n+ SQE + Literal Grep Fallback + Near-Dedupe"]
    FTS & VEC & GRAPH & L1 --> RRF
    Rules & RRF --> Render["Chronological Context Renderer\nStanding Rules -> Evidence -> Contested -> Recent -> Guardrail"]
```

---

## Benchmarks & Provider Comparison

### Architecture & Trade-offs

| Capability | **eling** | **MemPalace** | **Mem0 (OSS / Platform)** | **Supermemory** |
|---|---|---|---|---|
| **Runtime & Packaging** | Single Rust binary | Python package | Python / JS SDK + Cloud Platform | Hosted Memory API (+ self-hostable stack) |
| **Storage Backend** | Single local SQLite (`WAL` + `FTS5` + vectors + graph) | Local ChromaDB vector store | Vector DB (e.g. Qdrant) + optional graph DB | Managed cloud storage & hybrid index |
| **Write-Path LLM Calls** | **None (`$0`, <5 ms)** — verbatim L0 ledger | **None (`$0`)** — raw verbatim text | **Yes** — LLM fact extraction per ingest | **Yes** — LLM chunking & atomic memory extraction |
| **Retrieval Pipeline** | FTS5 BM25 + Local Embeddings + Entity Graph + RRF + SQE + Literal Grep | ChromaDB dense vectors + hybrid heuristics (+ optional LLM reranker) | Semantic + BM25 + Entity + Temporal rank fusion | Semantic + hybrid search injecting raw source chunks |
| **Fully Offline / Zero-API** | **Yes** (FTS-only or local `embeddinggemma-2` / ONNX) | **Yes** (Raw / Hybrid modes) | Partial (requires local LLM + embedder + vector DB) | Cloud-first API |
| **Hard-Scrub Unlearning** | **Transactional scrub** across L0, L1, FTS5, vectors, graph, `AGENTS.md` | Delete / re-index | API delete | Versioning (`updates`/`extends`/`derives`) + delete |
| **Coding Agent Integration** | Multi-harness CLI + hooks/plugins (Antigravity, Codex, Cursor, OpenCode, Hermes Agent) + `AGENTS.md` | MCP server + CLI | SDK + MCP integrations | API + SDK + MCP |
| **License** | Apache-2.0 | MIT | Apache-2.0 (OSS) / Proprietary (Platform v3) | MIT (OSS repo) / Managed SaaS |

### LongMemEval-S (500 Questions)

> **Methodology Note:** Retrieval recall (`R@K`) and end-to-end QA accuracy are **different metrics** and must not be mixed in the same column. Retrieval recall measures whether ground-truth evidence session(s) appear in the top-`K` retrieved results (deterministic, zero-LLM). End-to-end QA accuracy additionally runs an answering LLM and an LLM-as-judge. All competitor figures below are cited verbatim from each provider's official published benchmarks.

#### 1. Retrieval-Only Recall (Apples-to-Apples, LongMemEval-S)

| System & Mode | Eval Scope | `recall_any@5` (`R@5`) | `recall_any@10` (`R@10`) | `strict_all@5` | `strict_all@10` | `NDCG@10` | LLM Required | Source |
|---|---|---:|---:|---:|---:|---:|---|---|
| **eling — Hybrid (`embeddinggemma-2`)** | Full 500 | **99.6%** | **99.8%** | **94.6%** | **98.6%** | **0.966** | **None (`$0`)** | [RESULTS.md](docs/benchmarks/longmemeval/RESULTS.md) |
| **eling — FTS-Only (Zero-Embedding)** | Full 500 | **98.0%** | **99.0%** | **85.4%** | **91.8%** | **0.927** | **None (`$0`)** | [fts-only-summary.json](docs/benchmarks/longmemeval/receipts/fts-only-summary.json) |
| **MemPalace — Raw (ChromaDB)** | Full 500 | 96.6% | 98.2% | — | — | 0.889 | None (`$0`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |
| **MemPalace — Hybrid v4 (clean)** | Held-out 450 | 98.4% | 99.8% | — | — | 0.938 | None (`$0`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |
| **MemPalace — Hybrid v3 + Rerank** | Full 500 | 99.4% | 99.6% | — | — | 0.975 | Claude Haiku (`~$0.001/q`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |

- `eling` Hybrid (`embeddinggemma-2` GGUF Q4_K_XL, full dims, `sleep=false`) achieves **`0 misses@50`** (`100.0% strict_all@50`), `97.7% coverage@5`, `99.3% coverage@10`, and `0.960 NDCG@5` with zero LLM calls at write or query time.
- `eling` FTS-Only runs all 500 cases in **47.2 s** with zero embeddings, zero GPU, and zero API keys.
- Per-category breakdown and reproducible JSON/JSONL receipts live in [`docs/benchmarks/longmemeval/RESULTS.md`](docs/benchmarks/longmemeval/RESULTS.md) ([`hybrid-summary.json`](docs/benchmarks/longmemeval/receipts/hybrid-summary.json), [`fts-only-summary.json`](docs/benchmarks/longmemeval/receipts/fts-only-summary.json)).

### LoCoMo (Blind Held-Out Generalization, 1,536 Cat 1–4 Questions)

Evaluated out-of-the-box across all 10 multi-session conversations (`1,986` total QA: `1,536` Cat 1–4 with gold evidence, `446` Cat 5 adversarial, `4` skipped without evidence) with **zero LoCoMo-specific tuning** and zero LLM calls:

| Config | Scope | `cov@5` | `cov@10` | `any@5` | `any@10` | `strict_all@5` | `strict_all@10` | `NDCG@10` | `misses@50` | Source |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| **eling — Hybrid (`embeddinggemma-2`)** | Cat 1–4 (`1,536`) | **87.9%** | **94.4%** | **93.4%** | **97.7%** | **82.6%** | **90.5%** | **0.817** | **0** | [RESULTS.md](docs/benchmarks/locomo/RESULTS.md) |
| **eling — FTS-Only (Zero-Embedding)** | Cat 1–4 (`1,536`) | **87.2%** | **92.1%** | **93.2%** | **96.1%** | **81.5%** | **87.6%** | **0.824** | **1** | [fts-only-summary.json](docs/benchmarks/locomo/receipts/fts-only-summary.json) |

- Per-category Hybrid (`embeddinggemma-2`): `single-hop` **96.2% `any@5` / 99.2% `any@10`**, `temporal` **93.5% `any@5` / 97.5% `any@10`**, `multi-hop` **89.7% `any@5` / 97.2% `any@10`**, `open-domain` **78.3% `any@5` / 85.9% `any@10`**, `adversarial (Cat 5)` **95.7% `any@5` / 98.7% `any@10`**.
- `eling` FTS-Only evaluates all 10 conversations in **18.7 s** with zero embeddings and zero API calls. Full receipts live in [`docs/benchmarks/locomo/RESULTS.md`](docs/benchmarks/locomo/RESULTS.md) and [`.github/workflows/locomo-benchmark.yml`](.github/workflows/locomo-benchmark.yml).

#### 2. End-to-End QA Accuracy (LLM-as-Judge, Official Provider Reports)

| Provider & Setup | Overall QA Score | Retrieval Depth / Context | Answerer & Judge | Notes & Source |
|---|---:|---|---|---|
| **Mem0 Platform v3 (Managed)** | **94.8%** (`top_50`) / **94.4%** (`top_200`) | Top 50–200 (~6,787 mean tokens/query) | Production stack (LLM judge, ±1 pt) | Managed cloud pipeline; [Mem0 Docs](https://docs.mem0.ai/core-concepts/memory-evaluation) · [mem0ai/memory-benchmarks](https://github.com/mem0ai/memory-benchmarks) |
| **Mem0 OSS (Self-Hosted)** | **88.6% – 91.0%** | Qdrant + Qwen 600M embedder | GPT-5 answerer & judge (extraction: Gemma 4 31B / Llama 4 Maverick / GPT-OSS-120B / GPT-5) | Self-hosted OSS pipeline; [mem0ai/memory-benchmarks](https://github.com/mem0ai/memory-benchmarks) |
| **Supermemory (Public API, Nov 2026)** | **94.0%** (`94.2%` untuned) | 30 hybrid results (~5,012 tokens/query, 488 ms median search) | Claude Sonnet 5.5 answerer, `gpt-4o-2024-08-06` judge | Latest public API run; [supermemory.ai/research/runs/longmemeval](https://supermemory.ai/research/runs/longmemeval/) |
| **Supermemory (LongMemBench, May 2026)** | **85.2%** (Gemini 3 Pro) / **84.6%** (GPT-5) / **97%** (R@20 agg., GPT-4o) | Recall@20 with aggregation | GPT-4o / GPT-5 / Gemini 3 Pro, `gpt-4o` judge | Earlier evaluation report; [supermemory.ai/research/longmembench](https://supermemory.ai/research/longmembench/) |
| **eling — Hybrid (`qa_top_k=10`, `thinking=medium`)** | **92.2%** (`461/500`) | Top-10 local SQLite hybrid verbatim sessions (~28,114 mean tokens/query, `$0` write/retrieve, `sleep=false`) | `Deepseek V4.1 Flash 1017` (`reasoning_effort=medium`) answerer, `low` judge | Blind E2E replay (`0` parse failures; `94.5%` temporal, `95.8%` updates, `93.3%` abstention); [E2E_RESULTS.md](docs/benchmarks/longmemeval/E2E_RESULTS.md) · [e2e-summary.json](docs/benchmarks/longmemeval/receipts/e2e-summary.json) |
| **eling — Hybrid (`qa_top_k=10`, `thinking=none`)** | **83.0%** (`415/500`) | Top-10 local SQLite hybrid verbatim sessions (~28,089 mean tokens/query, `$0` write/retrieve, `sleep=false`) | `Deepseek V4.1 Flash 1017` (no reasoning) answerer & judge | Non-thinking reader ablation on identical retrieval ([run 48002291336](https://github.com/withabdul/eling/actions/runs/48002291336)) |

- **`eling` per-category E2E QA (`92.2%`, full 500):** `single-session-assistant` **100.0%**, `knowledge-update` **95.8%**, `single-session-user` **95.3%**, `temporal-reasoning` **94.5%**, `Abstention` **93.3%**, `single-session-preference` **90.0%**, `multi-session` **82.6%**.
- **Transparency note:** E2E QA scores across providers use different answering models, context budgets, and judges and are not strictly apples-to-apples; `eling` publishes full per-question JSONL receipts ([`e2e-receipts.jsonl`](docs/benchmarks/longmemeval/receipts/e2e-receipts.jsonl)) and its reproducible CI workflow ([`.github/workflows/e2e-benchmark.yml`](.github/workflows/e2e-benchmark.yml)).

### Retrieval Latency (CI Receipts, `ubuntu-latest` CPU)

Computed directly from the committed GitHub Actions JSONL receipts (`top_k=50`, `sleep=false`, local CPU `llama-server` with `embeddinggemma-2` Q4_K_XL):

| Workload & Scope | Mode | n | p50 (Median) | Mean | p95 | p99 | Source |
|---|---|---:|---:|---:|---:|---:|---|
| **Pure Recall** (LoCoMo, pre-ingested DB) | **FTS5-Only (`none`)** | 1,982 | **10 ms** | 8.9 ms | **11 ms** | 12 ms | [LATENCY.md](docs/benchmarks/LATENCY.md) |
| **Pure Recall** (LoCoMo, pre-ingested DB) | **Hybrid (`embeddinggemma-2`)** | 1,982 | **51 ms** | 51.5 ms | **66 ms** | 72 ms | [LATENCY.md](docs/benchmarks/LATENCY.md) |
| **Cold DB + Ingest (~48 sessions) + Recall** (LongMemEval-S) | **FTS5-Only (`none`)** | 500 | **96 ms** | 93.6 ms | **119 ms** | 123 ms | [LATENCY.md](docs/benchmarks/LATENCY.md) |
| **Cold DB + Ingest (~48 sessions) + Recall** (LongMemEval-S) | **Hybrid (`embeddinggemma-2`)** | 500 | **150 ms** | 158.9 ms | **230 ms** | 274 ms | [LATENCY.md](docs/benchmarks/LATENCY.md) |

- Full methodology, E2E QA answer/judge latency breakdown, real-world CLI startup notes, and a one-line verification script live in [`docs/benchmarks/LATENCY.md`](docs/benchmarks/LATENCY.md).

---

## Quick Start (For Humans)

### 1. One-Command Install (Recommended)

Install or upgrade the centralized `eling` CLI into `~/.eling/bin/` (`%USERPROFILE%\.eling\bin\`) and add it to your `PATH` without overwriting `~/.eling/memory.db` or `~/.eling/config.json`:

**macOS / Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex
```

Optional flags (or environment variables when piped) let you wire harness hooks, install the `eling` agent skill, and configure local **EmbeddingGemma 2** (`ollama` or `llama-server`):

```bash
# macOS / Linux: CLI + Antigravity plugin + eling skill + EmbeddingGemma 2 (Ollama)
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh \
  | ELING_HARNESS=antigravity ELING_WITH_SKILL=1 ELING_EMBED=ollama sh

# Or download & run directly with CLI flags (supports interactive prompts in a TTY)
curl -fsSLO https://raw.githubusercontent.com/withabdul/eling/main/install.sh
sh install.sh --harness antigravity --with-skill --embed ollama

# Uninstall binaries & PATH entry (preserves memory.db, config.json, and AGENTS.md)
sh install.sh --uninstall
```

```powershell
# Windows (PowerShell): CLI + Antigravity plugin + eling skill + EmbeddingGemma 2 (Ollama)
$env:ELING_HARNESS="antigravity"; $env:ELING_WITH_SKILL="1"; $env:ELING_EMBED="ollama"
irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex

# Uninstall binaries & PATH entry (preserves memory.db, config.json, and AGENTS.md)
$env:ELING_UNINSTALL="1"; irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex
```

> See [Getting Started](docs/getting-started.md) for all installer options (`--version`, `--harness all|codex|cursor|opencode`, `--embed llama-server`, `--no-modify-path`) and manual archive setup.

### 2. Install for Your Harness (Manual Setup)

#### Antigravity Plugin (Native)

1. Install the centralized `eling` binary into `~/.eling/bin/` (and add `~/.eling/bin` to your `PATH`) from `eling-cli-<target>.zip` (or `.tar.gz`).
2. Download `eling-<target>.zip` (or `.tar.gz`) from GitHub Releases and extract the `eling/` plugin config folder into:

```text
~/.gemini/config/plugins/eling/
```

The plugin automatically wires lifecycle hooks (`SessionStart`, `PreInvocation`, `Stop`, `PostToolUse`) and `rules/AGENTS.md` using the single centralized `eling` binary. (`eling mcp` is deprecated and no longer bundled by default.)

#### Install the `eling` Skill (All Harnesses)

Install the [`eling` skill](skills/eling/SKILL.md) across Antigravity, Codex CLI, Cursor, OpenCode, and other supported agents via [`skills`](https://skills.sh):

```bash
npx skills@latest add withabdul/eling
```

#### Multi-Harness Standalone (`Hermes Agent`, `Antigravity`, `Codex CLI`, `Cursor`, `OpenCode`, Any MCP Client)

Once `eling` is on your `PATH`, install any harness integration directly from the CLI (all templates are embedded in the binary):

```bash
eling integrations install hermes              # installs plugin + sets memory.provider in ~/.hermes/config.yaml
eling integrations install codex cursor        # wires hooks.json safely
eling integrations install all                 # installs every supported harness
eling integrations list                        # inspect installed status
```

| Harness | Config Templates | Hook Adapter / Integration |
|---|---|---|
| **Codex CLI** | `integrations/codex/hooks.json` | `eling hook --harness codex <event>` + `npx skills@latest add withabdul/eling` + `AGENTS.md` (legacy MCP deprecated) |
| **Cursor** | `integrations/cursor/hooks.json` | `eling hook --harness cursor <event>` + `npx skills@latest add withabdul/eling` (legacy MCP deprecated) |
| **OpenCode** | `integrations/opencode/eling-plugin.ts` | Thin Bun lifecycle plugin + `npx skills@latest add withabdul/eling` + `AGENTS.md` (legacy MCP deprecated) |
| **Hermes Agent** | `integrations/hermes/` | Zero-dependency Python `MemoryProvider` plugin (`eling hook --harness hermes <event>`) + frozen `AGENTS.md` + optional `expose_tools` |
| **Any MCP Client *(Deprecated)*** | `integrations/mcp/generic.json` | Legacy stdio MCP fallback (`eling mcp`) for clients without shell access |

#### Configure Embeddings via CLI

Forgot to pass `--embed` / `ELING_EMBED` during install? Configure local or OpenAI-compatible embeddings anytime — saved directly to `~/.eling/config.json` (active immediately without restarting your shell; `ELING_EMBED_*` env vars still take precedence if set):

```bash
eling embed install ollama                                              # pulls embeddinggemma-2 and writes ~/.eling/config.json
eling embed install llama-server                                        # writes ~/.eling/config.json + eling-embed-server launcher
eling embed install openai-compatible --url https://api.openai.com/v1 --model text-embedding-3-small --api-key "$OPENAI_API_KEY"
eling embed status                                                      # inspect effective provider, config, env overrides, and binaries
eling embed uninstall                                                   # remove saved embed config and local launchers
```

### 3. Use Directly via CLI

```bash
# Store a verbatim event (zero-LLM write)
eling ingest --verified "Migrated primary database to PostgreSQL"

# Store an active user-confirmed standing rule, preference, or fact (syncs AGENTS.md)
eling remember --item-type standing_rule "Always use bun runtime"
eling remember --item-type semantic_fact "Primary database is PostgreSQL"

# Hybrid recall (FTS5 + Vector + Entity Graph + SQE + Recent Turns)
eling recall "primary database"
eling recall --all-projects "primary database"

# Check database health, counts, scopes, and active providers
eling status --json

# Point-in-time historical recall (time-travel)
eling recall --as-of 2026-06-01T00:00:00Z "primary database"

# Initialize a team space (.eling.json) with Write-Single to acme and Read-Merge [acme, personal]
eling space init acme --author abdul
eling space show
eling space list

# Inspect per-author domain trust scores and unresolved CONTESTED claims
eling trust
eling conflicts

# Manual curation workflow (list/inspect/approve/edit/reject/resolve)
eling review list
eling review inspect <item_id>
eling review approve <item_id> --item-type standing_rule
eling review edit <item_id> --content "Always use bun" --verified true
eling review resolve <winner_id>
eling review reject <item_id> --purge

# Import an older per-plugin SQLite DB into the centralized ~/.eling/memory.db
eling migrate-db path/to/legacy/memory.db --rewrite-legacy-scope

# Exact literal or wildcard (*) search for error codes, file paths, or symbols
eling grep "ECONNREFUSED*"

# Inspect chronological L0 event ledger
eling timeline --limit 20

# Run one-shot off-path consolidation manually (with optional semantic dedup / LLM folding)
eling sleep --json
eling sleep --semantic-dedup --llm-fold --json

# Clear stored vectors and backfill all records after changing embedding model or dims
eling sleep --reembed --json

# Permanently scrub a topic across all tables, indexes, and AGENTS.md
eling forget "temporary staging token"

# Scan and scrub credentials already stored in memory.db (dry-run by default)
eling redact --dry-run
eling redact --apply --all-scopes

# Check for and install prebuilt CLI updates in place (SHA-256 verified)
eling update --check
eling update
```

### 4. Fast-Path Directives in Natural Chat (EN + ID)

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

### MCP Server Tools (`eling mcp` — Deprecated, JSON-RPC 2.0 over stdio)

> **Deprecated:** Prefer the `eling` CLI + lifecycle hooks + `eling` skill (`npx skills@latest add withabdul/eling`, source in [`skills/eling/SKILL.md`](skills/eling/SKILL.md)). `eling mcp` remains available as a legacy fallback for non-shell clients.

| Tool | Purpose | Required Args | Optional Args |
|---|---|---|---|
| `memory_search` | 3-path hybrid recall (FTS5 + vectors + entity graph + SQE + literal fallback) with Read-Merge | `query` (`string`) | `scope_uri`, `space`, `read_scopes`, `author_id`, `as_of` (ISO-8601), `limit` (`1..50`), `recent_turns` (`0..10`) |
| `memory_timeline` | Chronological verbatim L0 event inspection | *(none)* | `scope_uri`, `space`, `read_scopes`, `author_id`, `since` (ISO-8601), `until` (ISO-8601), `limit` (`1..100`) |
| `memory_grep` | Exact literal or `*` glob search on raw L0 events for error codes, paths, symbols | `pattern` (`string`) | `scope_uri`, `space`, `read_scopes`, `case_sensitive` (`bool`), `limit` (`1..50`) |
| `memory_forget` | Complete unlearning + lineage repair + `AGENTS.md` sync | `query` (`string`) | `scope_uri`, `space` |
| `memory_ingest` | Zero-LLM verbatim append to L0 event ledger from any MCP client | `text` (`string`) | `scope_uri`, `space`, `author` / `author_id`, `role`, `session_id`, `occurred_at`, `verified` (`bool`) |
| `memory_remember` | Store active user-confirmed `standing_rule`, `preference`, or `semantic_fact` + `AGENTS.md` sync | `content` (`string`) | `item_type`, `scope_uri`, `space`, `author_id`, `session_id` |
| `memory_sleep` | Run lease-guarded one-shot sleep consolidation and vector backfill | *(none)* | `scope_uri`, `space`, `batch_limit` (`1..500`), `reembed` (`bool`), `semantic_dedup` (`bool`), `llm_fold` (`bool`) |
| `memory_review` | Manual curation: list/inspect unverified & contested items, approve, edit, reject/purge, resolve conflicts | *(none)* | `action` (`list`/`inspect`/`approve`/`edit`/`reject`/`resolve`), `item_id`, `winner_id`, `loser_ids`, `content`, `item_type`, `status`, `verified`, `purge`, `scope_uri`, `space`, `read_scopes`, `author_id`, `limit` |

### Rendered Context Block Contract

`render_context_blocks` emits sections in strict deterministic order:

1. `[STANDING RULES & ACTIVE PREFERENCES]` *(when `include_standing_rules = true`; hooks omit this because `rules/AGENTS.md` is already loaded at prefix)*
2. `[RETRIEVED EVIDENCE — CHRONOLOGICAL]` *(raw verbatim slots `[RAW | ...]` + curated items `[ITEM | ...]`, sorted ascending by ISO-8601 timestamp)*
3. `[CONTESTED CLAIMS — VERIFY PROVENANCE]` *(present when active conflicting claims are marked `contested`)*
4. `[RECENT RAW TURNS]` *(present when `recent_turns_limit > 0`)*
5. `[VERIFICATION & ABSTENTION GUARDRAIL]` *(instructs reader to prefer latest active timestamps, surface both sides of `CONTESTED` claims, and abstain when evidence is absent)*

### Core Invariants

- **Centralized Store & Space Isolation:** All harnesses share `~/.eling/memory.db` by default (configurable via `~/.eling/config.json` or `ELING_DB_PATH`). Every query pre-filters `scope_uri` (`space:personal/proj:<slug>`, `space:<team>/proj:<slug>`, wildcard `space:<space>/proj:*`; legacy `user:me/proj:<slug>` still supported) **before** ranking, using **Write-Single / Read-Merge**.
- **Verifier-Gated Shared Writes & Anti-Poisoning:** `ItemType::ProceduralSkill` anywhere and `SemanticFact` / `StandingRule` in shared spaces require `ToolVerified` or `UserConfirmed` at runtime; prompt-injection poisoning payloads are rejected on write and quarantined during sleep with a trust penalty.
- **Deterministic CRT & Disagreement Surfacing:** Overlapping claims across authors are resolved via recency decay + evidence strength + per-author domain trust (30-day half-life). Ambiguous ties (`|Δscore| < 0.12`) are marked `CONTESTED` and surfaced with full provenance instead of last-write-wins overwrites.
- **Lineage & Unlearning:** Curated items store `source_event_ids`. Superseding or forgetting a source event repairs or removes dependent items so stale or deleted facts cannot resurface.
- **Delta Injection:** `PreInvocation` tracks injected record IDs per `conversationId` (`conversation_injections`) and skips mid-turn re-injection (`invocationNum > 1`).
- **Fail-Open Hooks:** Embedding calls respect a strict timeout budget (`ELING_EMBED_TIMEOUT_MS`) and fall back gracefully to FTS5 + entity graph + literal grep if the embedding endpoint is unreachable.

### Configuration (Environment Variables)

| Variable | Default | Description |
|---|---|---|
| `ELING_DB_PATH` | `~/.eling/memory.db` (or `db_path` in `~/.eling/config.json`) | Centralized local SQLite database file path across all harnesses |
| `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md`, then `~/.eling/AGENTS.md` | Auto-generated standing rules markdown path |
| `ELING_SCOPE_URI` | Auto-derived `space:<space>/proj:<cwd>` | Explicit Scope URI override |
| `ELING_SPACE` | `space` in `.eling.json` / `~/.eling/config.json`, then `personal` | Active space namespace (`personal` or team space slug) |
| `ELING_AUTHOR` | `author` in `.eling.json` / `~/.eling/config.json` / OS user | Provenance author identifier separated from `actor_role` |
| `ELING_REDACT` | `true` (or `redaction.enabled` in config) | Write-path secret/credential redaction (`0`/`false` to disable) |
| `ELING_REDACT_ALLOW` | *(unset)* | Comma-separated literal values exempt from redaction |
| `ELING_REDACT_ALLOW_KEYS` | *(unset)* | Comma-separated env/config key names exempt from `env_secret` redaction |
| `ELING_REDACT_DISABLE_KINDS` | *(unset)* | Comma-separated kinds to disable (`private_key`, `connection_string`, `auth_header`, `jwt`, `api_key`, `env_secret`) |
| `ELING_EMBED_PROVIDER` | `embed.provider` in `~/.eling/config.json`, then `none` | `ollama`, `openai-compatible` (`openai`), `onnx` (with `--features local-onnx`), or `none` (configure via `eling embed install`) |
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
| `ELING_DECISION_PROVIDER` | `heuristic` | System One Decisions API provider: `heuristic` (zero-API), `gemini`, `jev`, or `http` |
| `ELING_DECISION_MODEL` | `gemini-decision-1` / `jev-latest` / `default` | Model identifier for Decisions API requests |
| `ELING_DECISION_URL` | Provider default | Base URL or generic endpoint for Decisions API |
| `ELING_DECISION_API_KEY` | Falls back to `GEMINI_API_KEY` / `JEV_API_KEY` | API key for `gemini`, `jev`, or optional Bearer auth for `http` |
| `ELING_DECISION_TIMEOUT_MS` | `5000` | Request timeout budget (ms) for Decisions API calls (fail-open to `heuristic`) |
| `ELING_DECISION_PREINVOCATION_FILTER` | `false` | Opt-in `PreInvocation` recall candidate filter/reranker via Decisions API |
| `ELING_SLEEP_SEMANTIC_DEDUP` | `false` | Opt-in semantic deduplication across embedded active items during sleep |
| `ELING_SLEEP_SEMANTIC_DEDUP_THRESHOLD` | `0.88` | Cosine similarity threshold for semantic item deduplication |
| `ELING_SLEEP_LLM_FOLD` | `false` | Opt-in LLM-assisted summarization when folding episodic note clusters |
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
│   ├── mod.rs           # SessionStart, PreInvocation, Stop, PostToolUse (multi-harness shell receipts)
│   ├── adapter.rs       # Harness adapters normalizing stdin/stdout for Antigravity, Codex, and Cursor
│   ├── transcript.rs    # Incremental JSONL transcript reader and XML wrapper sanitizer
│   └── process.rs       # Detached sleep worker spawner and cross-platform PID liveness
├── mcp/
│   ├── mod.rs           # Stdio JSON-RPC 2.0 MCP server (7 read/write/sleep tools)
│   └── tools.rs         # MCP tool JSON schemas
└── main.rs              # CLI entry point (ingest, recall, grep, forget, timeline, sleep, hook, mcp)

integrations/            # Ready-to-use configs/plugins for Codex CLI, Cursor, OpenCode, Hermes Agent, and generic MCP clients

tests/
├── core_tests.rs        # Store, retrieval, fast-path, sleep curation, hooks, and MCP tests
└── eval_harness.rs      # 50-case LongMemEval-style suite + 15 adversarial rule probes
```

---

## Documentation

Detailed guides live in [`docs/`](docs/README.md):

- **[Documentation Hub (`docs/README.md`)](docs/README.md)** — Reading paths and complete guide index.
- **[Getting Started](docs/getting-started.md)** — Installation, centralized `~/.eling/` layout, 5-minute CLI quickstart, EN/ID fast-path directives, and legacy DB migration.
- **[Architecture](docs/architecture.md)** — Split-Plane architecture (`L0`/`L1`/`AGENTS.md`), SQLite WAL schema, module map, and core runtime invariants.
- **[Retrieval & Sleep Pipeline](docs/retrieval-and-sleep.md)** — 3-path hybrid recall, scoring formulas, time-travel, delta injection, one-shot sleep consolidation, Decisions API, and hard-scrub unlearning.
- **[Spaces, Provenance & Governance](docs/spaces-and-governance.md)** — Scope URIs, Write-Single / Read-Merge, author trust decay, verifier-gated shared writes, anti-poisoning, Deterministic CRT, and manual curation.
- **[CLI & MCP Reference](docs/cli-and-mcp.md)** — Full CLI flags/subcommands and all 8 JSON-RPC 2.0 stdio MCP tools (`eling mcp`).
- **[Harness Integrations](docs/integrations.md)** — Antigravity, Codex CLI, Cursor, OpenCode, Hermes Agent, generic MCP clients, and lifecycle hook protocols.
- **[Configuration & Troubleshooting](docs/configuration.md)** — `~/.eling/config.json`, `.eling.json`, full environment variable reference, embedding provider playbooks, and FAQ.
- **[Development & Benchmarks](docs/development.md)** — Building, feature flags (`local-onnx`), unit/integration/eval tests, LongMemEval-S benchmarks, and CI/CD.
- **[Domain Glossary](GLOSSARY.md)** — Canonical terminology across the codebase.

---

## CI/CD & Releases

- **Continuous Integration** (`.github/workflows/ci.yml`): Runs `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, unit/integration/eval tests across `ubuntu-latest`, `windows-latest`, and `macos-latest`, plus `--features local-onnx` compilation checks.
- **LongMemEval Benchmark Workflow** (`.github/workflows/benchmark.yml`): Manual `workflow_dispatch` benchmark runner supporting sharded `hybrid` (`embeddinggemma-2` via `llama-server`) and `fts-only` evaluation on LongMemEval-S with persisted JSON/JSONL receipts.
- **Release Packaging** (`.github/workflows/release.yml`): Tagging a release (e.g., `git tag v0.1.2 && git push --tags`) builds cross-platform binaries and packages ready-to-install Antigravity plugin archives.

---

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (see [NOTICE](NOTICE)). Copyright (c) 2026 `withabdul`.
