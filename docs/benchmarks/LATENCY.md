# Retrieval & End-to-End Latency Benchmarks

All figures below are computed directly from the committed GitHub Actions JSONL receipts (runner: `ubuntu-latest` CPU, `llama-server` with `unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL --no-mmproj --embeddings`, `sleep=false`, `top_k=50`).

> **Methodology Transparency:** Do not mix **pure query recall** with **per-case ingest + recall** or **LLM answer generation**. Each harness measures a different scope, documented explicitly below with links to the exact timer lines in code.

---

## 1. Pure Retrieval Recall Latency (LoCoMo CI)

- **Scope measured:** Pure in-process `HybridRetriever::recall(&query)` + session ranking on an already-populated SQLite store (19–32 sessions per conversation, mean `27.7` sessions) — see [`examples/bench_locomo/main.rs`](../../examples/bench_locomo/main.rs) (`case_start` starts immediately before `RecallQuery::new`).
- **Commit:** `b99942bfbad44a1c68e442f548b745ada14aaf89`
- **Workflow Run:** https://github.com/withabdul/eling/actions/runs/48051874599
- **Sample Size:** `n = 1,982` queries across all 10 conversations (`top_k = 50`)

| Mode | n | Min | p50 (Median) | Mean | p95 | p99 | Max | Receipt |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| **FTS5-Only (`none`)** | 1,982 | 0 ms | **10 ms** | 8.9 ms | **11 ms** | 12 ms | 22 ms | [fts-only-receipts.jsonl](locomo/receipts/fts-only-receipts.jsonl) |
| **Hybrid (`embeddinggemma-2`, CPU `llama-server`)** | 1,982 | 33 ms | **51 ms** | 51.5 ms | **66 ms** | 72 ms | 107 ms | [hybrid-receipts.jsonl](locomo/receipts/hybrid-receipts.jsonl) |

- Every Hybrid query embeds the query text live via local HTTP (`127.0.0.1:8080/v1/embeddings`) on CPU-only GitHub Actions runners (`ubuntu-latest`), then executes FTS5 BM25 + dense cosine scan + entity graph + RRF fusion + SQE.
- For reference, published cloud memory APIs (e.g., Supermemory public API, Nov 2026) report **488 ms** median search latency including network round-trip.

---

## 2. Full-Case Lifecycle Latency: Cold DB + Ingest + Recall (LongMemEval-S CI)

- **Scope measured:** Complete isolated case lifecycle — `MemoryStore::open_in_memory()`, ingesting all 38–62 haystack sessions (mean `47.7` sessions) into L0 + FTS5 + entity graph, loading cached chunk vectors (Hybrid mode), and executing `HybridRetriever::recall(&query)` — see [`examples/bench_longmemeval/evaluate.rs`](../../examples/bench_longmemeval/evaluate.rs) (`case_start` starts before `MemoryStore::open_in_memory()`).
- **Commit:** `b99942bfbad44a1c68e442f548b745ada14aaf89`
- **Workflow Run:** https://github.com/withabdul/eling/actions/runs/48051869153
- **Sample Size:** `n = 500` isolated cases (`top_k = 50`, `shards = 20` for Hybrid)

| Mode | n | Min | p50 (Median) | Mean | p95 | p99 | Max | Receipt |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| **FTS5-Only (`none`)** | 500 | 53 ms | **96 ms** | 93.6 ms | **119 ms** | 123 ms | 128 ms | [fts-only-receipts.jsonl](longmemeval/receipts/fts-only-receipts.jsonl) |
| **Hybrid (`embeddinggemma-2`, cached chunks)** | 500 | 104 ms | **150 ms** | 158.9 ms | **230 ms** | 274 ms | 744 ms | [hybrid-receipts.jsonl](longmemeval/receipts/hybrid-receipts.jsonl) |

> **Note:** Because this timer includes creating a fresh SQLite DB and ingesting ~48 multi-turn sessions per question, it is an **upper bound** on single-query recall latency rather than a pure query metric.

---

## 3. End-to-End QA Latency Breakdown (LongMemEval-S E2E CI)

- **Scope measured:** External LLM answer generation (`qa.answer_latency_ms`) and LLM judge scoring (`qa.judge_latency_ms`) replayed over top-10 retrieved verbatim sessions (~28,114 mean prompt tokens).
- **Commit:** `17f9ba0f131e01ed1775eb223abfcb3df0f7cac8`
- **Workflow Run:** https://github.com/withabdul/eling/actions/runs/48017344502
- **Models:** `deepseek-v4.1-flash-eoy-holiday` (`thinking=medium` answerer, `thinking=low` judge)

| Stage | n | Min | p50 (Median) | Mean | p95 | p99 | Max | Receipt |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| **Answerer LLM (`thinking=medium`)** | 500 | 1,354 ms | **2,647 ms** | 5,241.9 ms | 15,058 ms | 38,721 ms | 124,440 ms | [e2e-receipts.jsonl](longmemeval/receipts/e2e-receipts.jsonl) |
| **Judge LLM (`thinking=low`)** | 500 | 513 ms | **1,226 ms** | 2,759.9 ms | 8,058 ms | 34,459 ms | 85,932 ms | [e2e-receipts.jsonl](longmemeval/receipts/e2e-receipts.jsonl) |

Local retrieval (`~10 ms` FTS5-only / `~51 ms` Hybrid) accounts for roughly **1–2%** of end-to-end QA wall-clock latency.

---

## 4. Real-World CLI Factors

When invoking `eling recall` from shell hooks (`PreInvocation`) instead of an in-process Rust library call, end-to-end wall-clock time adds two practical components:

1. **Process spawn & SQLite open:** Cold binary startup + opening `~/.eling/memory.db` (WAL) adds ~10–45 ms depending on OS (faster on Linux/macOS, slightly higher on Windows).
2. **Local embedding inference:** Query embedding latency depends on your local provider (`llama-server` / Ollama / ONNX), quantization (`Q4_K_XL` vs `Q8_0`), and CPU vs GPU offload. Eling enforces `ELING_EMBED_TIMEOUT_MS` (default fail-open) so a slow or offline embedding server automatically degrades to FTS5 + entity graph without blocking the agent.

---

## 5. Verify These Numbers Yourself

All percentiles above use nearest-rank indexing (`floor((n - 1) * p)`) and can be reproduced directly from the committed receipts:

```bash
python3 - <<'PY'
import json, math

def summarize(path, extract):
    vals = sorted(extract(json.loads(line)) for line in open(path, encoding="utf-8"))
    n = len(vals)
    pct = lambda p: vals[math.floor((n - 1) * p)]
    print(f"{path}: n={n} min={vals[0]} p50={pct(0.50)} mean={sum(vals)/n:.1f} p95={pct(0.95)} p99={pct(0.99)} max={vals[-1]}")

summarize("docs/benchmarks/locomo/receipts/fts-only-receipts.jsonl", lambda r: r["latency_ms"])
summarize("docs/benchmarks/locomo/receipts/hybrid-receipts.jsonl", lambda r: r["latency_ms"])
summarize("docs/benchmarks/longmemeval/receipts/fts-only-receipts.jsonl", lambda r: r["latency_ms"])
summarize("docs/benchmarks/longmemeval/receipts/hybrid-receipts.jsonl", lambda r: r["latency_ms"])
summarize("docs/benchmarks/longmemeval/receipts/e2e-receipts.jsonl", lambda r: r["qa"]["answer_latency_ms"])
summarize("docs/benchmarks/longmemeval/receipts/e2e-receipts.jsonl", lambda r: r["qa"]["judge_latency_ms"])
PY
```
