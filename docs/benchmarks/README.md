# Benchmarks

This page collects all published Eling results and compares them with other memory tools. Each number links to its source or raw receipts. To run the benchmarks yourself, see [Development & Benchmarks](../development.md).

## Architecture & Trade-offs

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

## LongMemEval-S (500 Questions)

> **Methodology Note:** Retrieval recall (`R@K`) and end-to-end QA accuracy are **different metrics** and must not be mixed in the same column. Retrieval recall measures whether ground-truth evidence session(s) appear in the top-`K` retrieved results (deterministic, zero-LLM). End-to-end QA accuracy additionally runs an answering LLM and an LLM-as-judge. All competitor figures below are cited verbatim from each provider's official published benchmarks.

### Retrieval-Only Recall (Apples-to-Apples)

| System & Mode | Eval Scope | `recall_any@5` (`R@5`) | `recall_any@10` (`R@10`) | `strict_all@5` | `strict_all@10` | `NDCG@10` | LLM Required | Source |
|---|---|---:|---:|---:|---:|---:|---|---|
| **eling — Hybrid (`embeddinggemma-2`)** | Full 500 | **99.6%** | **99.8%** | **94.6%** | **98.6%** | **0.966** | **None (`$0`)** | [RESULTS.md](longmemeval/RESULTS.md) |
| **eling — FTS-Only (Zero-Embedding)** | Full 500 | **98.0%** | **99.0%** | **85.4%** | **91.8%** | **0.927** | **None (`$0`)** | [fts-only-summary.json](longmemeval/receipts/fts-only-summary.json) |
| **MemPalace — Raw (ChromaDB)** | Full 500 | 96.6% | 98.2% | — | — | 0.889 | None (`$0`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |
| **MemPalace — Hybrid v4 (clean)** | Held-out 450 | 98.4% | 99.8% | — | — | 0.938 | None (`$0`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |
| **MemPalace — Hybrid v3 + Rerank** | Full 500 | 99.4% | 99.6% | — | — | 0.975 | Claude Haiku (`~$0.001/q`) | [MemPalace BENCHMARKS.md](https://github.com/MemPalace/mempalace/blob/main/benchmarks/BENCHMARKS.md) |

- `eling` Hybrid (`embeddinggemma-2` GGUF Q4_K_XL, full dims, `sleep=false`) achieves **`0 misses@50`** (`100.0% strict_all@50`), `97.7% coverage@5`, `99.3% coverage@10`, and `0.960 NDCG@5` with zero LLM calls at write or query time.
- `eling` FTS-Only runs all 500 cases in **47.2 s** with zero embeddings, zero GPU, and zero API keys.
- Per-category breakdown and reproducible JSON/JSONL receipts live in [`longmemeval/RESULTS.md`](longmemeval/RESULTS.md) ([`hybrid-summary.json`](longmemeval/receipts/hybrid-summary.json), [`fts-only-summary.json`](longmemeval/receipts/fts-only-summary.json)).

## LoCoMo (Blind Held-Out Generalization, 1,536 Cat 1–4 Questions)

Evaluated out-of-the-box across all 10 multi-session conversations (`1,986` total QA: `1,536` Cat 1–4 with gold evidence, `446` Cat 5 adversarial, `4` skipped without evidence) with **zero LoCoMo-specific tuning** and zero LLM calls:

| Config | Scope | `cov@5` | `cov@10` | `any@5` | `any@10` | `strict_all@5` | `strict_all@10` | `NDCG@10` | `misses@50` | Source |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| **eling — Hybrid (`embeddinggemma-2`)** | Cat 1–4 (`1,536`) | **87.9%** | **94.4%** | **93.4%** | **97.7%** | **82.6%** | **90.5%** | **0.817** | **0** | [RESULTS.md](locomo/RESULTS.md) |
| **eling — FTS-Only (Zero-Embedding)** | Cat 1–4 (`1,536`) | **87.2%** | **92.1%** | **93.2%** | **96.1%** | **81.5%** | **87.6%** | **0.824** | **1** | [fts-only-summary.json](locomo/receipts/fts-only-summary.json) |

- Per-category Hybrid (`embeddinggemma-2`): `single-hop` **96.2% `any@5` / 99.2% `any@10`**, `temporal` **93.5% `any@5` / 97.5% `any@10`**, `multi-hop` **89.7% `any@5` / 97.2% `any@10`**, `open-domain` **78.3% `any@5` / 85.9% `any@10`**, `adversarial (Cat 5)` **95.7% `any@5` / 98.7% `any@10`**.
- `eling` FTS-Only evaluates all 10 conversations in **18.7 s** with zero embeddings and zero API calls. Full receipts live in [`locomo/RESULTS.md`](locomo/RESULTS.md) and [`.github/workflows/locomo-benchmark.yml`](../../.github/workflows/locomo-benchmark.yml).

## LongMemEval-S End-to-End QA Accuracy (LLM-as-Judge, Official Provider Reports)

| Provider & Setup | Overall QA Score | Retrieval Depth / Context | Answerer & Judge | Notes & Source |
|---|---:|---|---|---|
| **Mem0 Platform v3 (Managed)** | **94.8%** (`top_50`) / **94.4%** (`top_200`) | Top 50–200 (~6,787 mean tokens/query) | Production stack (LLM judge, ±1 pt) | Managed cloud pipeline; [Mem0 Docs](https://docs.mem0.ai/core-concepts/memory-evaluation) · [mem0ai/memory-benchmarks](https://github.com/mem0ai/memory-benchmarks) |
| **Mem0 OSS (Self-Hosted)** | **88.6% – 91.0%** | Qdrant + Qwen 600M embedder | GPT-5 answerer & judge (extraction: Gemma 4 31B / Llama 4 Maverick / GPT-OSS-120B / GPT-5) | Self-hosted OSS pipeline; [mem0ai/memory-benchmarks](https://github.com/mem0ai/memory-benchmarks) |
| **Supermemory (Public API, Nov 2026)** | **94.0%** (`94.2%` untuned) | 30 hybrid results (~5,012 tokens/query, 488 ms median search) | Claude Sonnet 5.5 answerer, `gpt-4o-2024-08-06` judge | Latest public API run; [supermemory.ai/research/runs/longmemeval](https://supermemory.ai/research/runs/longmemeval/) |
| **Supermemory (LongMemBench, May 2026)** | **85.2%** (Gemini 3 Pro) / **84.6%** (GPT-5) / **97%** (R@20 agg., GPT-4o) | Recall@20 with aggregation | GPT-4o / GPT-5 / Gemini 3 Pro, `gpt-4o` judge | Earlier evaluation report; [supermemory.ai/research/longmembench](https://supermemory.ai/research/longmembench/) |
| **eling — Hybrid (`qa_top_k=10`, `thinking=medium`)** | **92.2%** (`461/500`) | Top-10 local SQLite hybrid verbatim sessions (~28,114 mean tokens/query, `$0` write/retrieve, `sleep=false`) | `Deepseek V4.1 Flash 1017` (`reasoning_effort=medium`) answerer, `low` judge | Blind E2E replay (`0` parse failures; `94.5%` temporal, `95.8%` updates, `93.3%` abstention); [E2E_RESULTS.md](longmemeval/E2E_RESULTS.md) · [e2e-summary.json](longmemeval/receipts/e2e-summary.json) |
| **eling — Hybrid (`qa_top_k=10`, `thinking=none`)** | **83.0%** (`415/500`) | Top-10 local SQLite hybrid verbatim sessions (~28,089 mean tokens/query, `$0` write/retrieve, `sleep=false`) | `Deepseek V4.1 Flash 1017` (no reasoning) answerer & judge | Non-thinking reader ablation on identical retrieval ([run 48002291336](https://github.com/withabdul/eling/actions/runs/48002291336)) |

- **`eling` per-category E2E QA (`92.2%`, full 500):** `single-session-assistant` **100.0%**, `knowledge-update` **95.8%**, `single-session-user` **95.3%**, `temporal-reasoning` **94.5%**, `Abstention` **93.3%**, `single-session-preference` **90.0%**, `multi-session` **82.6%**.
- **Transparency note:** E2E QA scores across providers use different answering models, context budgets, and judges and are not strictly apples-to-apples; `eling` publishes full per-question JSONL receipts ([`e2e-receipts.jsonl`](longmemeval/receipts/e2e-receipts.jsonl)) and its reproducible CI workflow ([`.github/workflows/e2e-benchmark.yml`](../../.github/workflows/e2e-benchmark.yml)).

## Retrieval Latency (CI Receipts, `ubuntu-latest` CPU)

Computed directly from the committed GitHub Actions JSONL receipts (`top_k=50`, `sleep=false`, local CPU `llama-server` with `embeddinggemma-2` Q4_K_XL):

| Workload & Scope | Mode | n | p50 (Median) | Mean | p95 | p99 | Source |
|---|---|---:|---:|---:|---:|---:|---|
| **Pure Recall** (LoCoMo, pre-ingested DB) | **FTS5-Only (`none`)** | 1,982 | **10 ms** | 8.9 ms | **11 ms** | 12 ms | [LATENCY.md](LATENCY.md) |
| **Pure Recall** (LoCoMo, pre-ingested DB) | **Hybrid (`embeddinggemma-2`)** | 1,982 | **51 ms** | 51.5 ms | **66 ms** | 72 ms | [LATENCY.md](LATENCY.md) |
| **Cold DB + Ingest (~48 sessions) + Recall** (LongMemEval-S) | **FTS5-Only (`none`)** | 500 | **96 ms** | 93.6 ms | **119 ms** | 123 ms | [LATENCY.md](LATENCY.md) |
| **Cold DB + Ingest (~48 sessions) + Recall** (LongMemEval-S) | **Hybrid (`embeddinggemma-2`)** | 500 | **150 ms** | 158.9 ms | **230 ms** | 274 ms | [LATENCY.md](LATENCY.md) |

- Full methodology, E2E QA answer/judge latency breakdown, real-world CLI startup notes, and a one-line verification script live in [`LATENCY.md`](LATENCY.md).
