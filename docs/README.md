# Eling Documentation

Welcome to the official documentation for **Eling** (`v0.6.1`) — a local-first, high-recall long-term memory engine for AI coding agents built in Rust as a single SQLite-backed binary.

## Documentation Map

| Guide | Audience | What You Will Learn |
|---|---|---|
| **[Getting Started](getting-started.md)** | New Users | Install binaries or build from source, run your first ingest/recall/forget cycle, use EN/ID fast-path directives, and migrate legacy databases. |
| **[Architecture](architecture.md)** | Engineers & Contributors | Split-Plane design (`L0` verbatim ledger, `L1` curated items, static `AGENTS.md`), SQLite WAL schema, chunking pipeline, module map, and runtime invariants. |
| **[Retrieval & Sleep Pipeline](retrieval-and-sleep.md)** | Engineers & Power Users | 3-path hybrid recall (FTS5 + local embeddings + entity graph), RRF/SQE/PRF/temporal scoring, time-travel, delta injection, one-shot sleep consolidation, Decisions API, and hard-scrub unlearning. |
| **[Spaces, Provenance & Governance](spaces-and-governance.md)** | Teams & Maintainers | Centralized `~/.eling/memory.db`, Scope URIs, Write-Single / Read-Merge, author trust decay, verifier-gated shared writes, anti-poisoning, Deterministic CRT, and the manual review queue. |
| **[CLI & MCP Reference](cli-and-mcp.md)** | Users & AI Agents | Complete reference for every `eling` CLI command/flag and all 8 JSON-RPC 2.0 stdio MCP tools (`eling mcp`). |
| **[Harness Integrations](integrations.md)** | Integrators | Setup guides and wire protocols for Antigravity, Codex CLI, Cursor, OpenCode, generic MCP clients, and custom harnesses. |
| **[Configuration & Troubleshooting](configuration.md)** | Operators & Users | Precedence rules for `~/.eling/config.json`, `.eling.json`, environment variables, embedding/LLM/decision providers, and troubleshooting. |
| **[Development & Benchmarks](development.md)** | Contributors | Building with feature flags (`local-onnx`), running unit/integration/eval tests, LongMemEval-S benchmarking, CI/CD, and release packaging. |

## Related Project Files

- **[README.md](../README.md)** — Project overview, feature highlights, and LongMemEval-S provider comparison.
- **[GLOSSARY.md](../GLOSSARY.md)** — Canonical domain terminology (`Event`, `Memory Item`, `Scope URI`, `Space`, `Deterministic CRT`, `Lineage`, etc.).
- **[LongMemEval-S Results](benchmarks/longmemeval/RESULTS.md)** — Reproducible retrieval recall metrics and receipts (`Hybrid 99.6% R@5`, `FTS-Only 98.0% R@5`).
- **[LongMemEval-S E2E QA Results](benchmarks/longmemeval/E2E_RESULTS.md)** — End-to-end QA benchmark receipts (`92.2%` overall accuracy on full 500).
- **[LoCoMo Results](benchmarks/locomo/RESULTS.md)** — Blind held-out retrieval benchmark receipts (`Hybrid 97.7% any@10`, `FTS-Only 96.1% any@10`).
- **[Retrieval & E2E Latency](benchmarks/LATENCY.md)** — Verified p50/p95/p99 latency percentiles from committed CI receipts (pure recall, full-case ingest + recall, and E2E QA breakdown).

## Recommended Reading Paths

- **Just want to use Eling with your coding agent?**
  Read [Getting Started](getting-started.md) → [Harness Integrations](integrations.md) → [Configuration & Troubleshooting](configuration.md).
- **Setting up shared team spaces or curating memory conflicts?**
  Read [Spaces, Provenance & Governance](spaces-and-governance.md) → [CLI & MCP Reference](cli-and-mcp.md).
- **Contributing code, tuning retrieval, or running benchmarks?**
  Read [Architecture](architecture.md) → [Retrieval & Sleep Pipeline](retrieval-and-sleep.md) → [Development & Benchmarks](development.md).
