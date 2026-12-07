# Development & Benchmarks

This guide covers building Eling from source, running the test and evaluation suites, reproducing LongMemEval-S benchmarks, and understanding the CI/CD and release pipelines.

---

## 1. Repository Layout

```text
eling/
├── src/                      # Core Rust crate (lib + eling binary)
├── tests/
│   ├── common/               # Shared test helpers
│   ├── core_tests/           # Integration tests (store, retrieval, sleep, hooks, MCP)
│   └── eval_harness/         # 50-case LongMemEval-style eval suite + rule & temporal probes
├── examples/
│   └── bench_longmemeval/    # Full LongMemEval-S benchmark runner with SQLite embed cache & sharding
├── integrations/             # Config templates for Codex CLI, Cursor, OpenCode, generic MCP
├── plugin/                   # Antigravity plugin manifest, hooks, MCP config, and AGENTS.md template
├── docs/                     # Project documentation and LongMemEval-S receipts
├── .github/workflows/        # CI, LongMemEval benchmark, and cross-platform release workflows
├── Cargo.toml                # Crate manifest (Rust 1.85+, edition 2021)
└── GLOSSARY.md               # Canonical domain glossary
```

---

## 2. Building & Feature Flags

### Toolchain Requirements

- **Rust**: `1.85+` (MSRV set in `Cargo.toml`)
- **Components**: `rustfmt`, `clippy`

### Common Cargo Commands

```bash
# Fast typecheck
cargo check --all-targets

# Release binary (LTO + strip + opt-level="z")
cargo build --release

# Check optional embedded ONNX embedder (fastembed)
cargo check --features local-onnx --all-targets

# Format & lint (matches CI)
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

---

## 3. Running Tests & Evaluation Harness

Run all unit tests, integration tests, and the built-in evaluation harness:

```bash
cargo test --all-targets
```

Run specific test suites:

```bash
# Library unit tests only (core, store, retrieval, sleep, hooks, http)
cargo test --lib

# Integration test suite (store, retrieval, sleep, hooks, MCP)
cargo test --test core_tests

# Built-in 50-case LongMemEval-style + adversarial rule & temporal probe harness
cargo test --test eval_harness
```

Unit tests live alongside each pipeline module as dedicated `tests.rs` submodules (`src/core/tests.rs`, `src/store/tests.rs`, `src/retrieval/tests.rs`, `src/sleep/tests.rs`, `src/hooks/tests.rs`, `src/http/tests.rs`, `src/http/decision/tests.rs`, `src/store/search/tests.rs`, `src/core/chunking/tests.rs`, `src/retrieval/temporal/tests.rs`).

---

## 4. LongMemEval-S Benchmarking (`examples/bench_longmemeval`)

Eling ships a deterministic retrieval benchmark runner for the 500-question `longmemeval_s_cleaned.json` dataset. Latest published results and receipts live in [`docs/benchmarks/longmemeval/RESULTS.md`](benchmarks/longmemeval/RESULTS.md).

### Running Locally (FTS5-Only)

1. Download `longmemeval_s_cleaned.json` from HuggingFace (`xiaowu0162/longmemeval-cleaned`).
2. Build and run the benchmark binary:

```bash
cargo build --release --example bench_longmemeval

./target/release/examples/bench_longmemeval \
  --dataset path/to/longmemeval_s_cleaned.json \
  --limit 500 \
  --embed-provider none \
  --receipts-out fts-only-receipts.jsonl \
  --summary-json fts-only-summary.json \
  --summary-md fts-only-summary.md
```

### Running Locally (Hybrid with `llama-server` + EmbeddingGemma-2)

Start `llama-server` on `http://127.0.0.1:8080/v1`, then run with a persistent SQLite embedding cache (`--embed-cache`) so repeat experiments skip recomputing document embeddings:

```bash
./target/release/examples/bench_longmemeval \
  --dataset path/to/longmemeval_s_cleaned.json \
  --limit 500 \
  --embed-provider openai-compatible \
  --embed-url http://127.0.0.1:8080/v1 \
  --embed-model embeddinggemma-2 \
  --embed-cache .bench-cache/embeddings.sqlite \
  --receipts-out hybrid-receipts.jsonl \
  --summary-json hybrid-summary.json \
  --summary-md hybrid-summary.md
```

Sharding flags (`--shard-index`, `--shard-count`) and `--merge-receipts` allow parallel evaluation across workers, matching the GitHub Actions workflow.

### Running via GitHub Actions

Trigger `.github/workflows/benchmark.yml` via `workflow_dispatch` with configurable inputs:
- `mode`: `both` | `hybrid` | `fts-only`
- `limit`: number of LongMemEval-S questions (`500` = full)
- `shards`: `1..20` parallel runners for hybrid EmbeddingGemma-2
- `hf_model`: default `unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`
- `embed_dims`: optional Matryoshka truncation (empty = full `768`)
- `run_sleep`: toggle heuristic `SleepConsolidator` before retrieval
- `save_to_docs`: automatically commits updated `RESULTS.md` and JSON/JSONL receipts to `docs/benchmarks/longmemeval/`

---

## 5. CI/CD & Release Packaging

### Continuous Integration ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml))

Runs on every push to `main`/`master` and every pull request:
- `cargo fmt --all -- --check` (Ubuntu)
- `cargo clippy --all-targets -- -D warnings` (Ubuntu, Windows, macOS)
- `cargo test --all-targets` (Ubuntu, Windows, macOS)
- `cargo check --features local-onnx --all-targets` (Ubuntu)

### Cross-Platform Releases ([`.github/workflows/release.yml`](../.github/workflows/release.yml))

Tagging a commit (`git tag v0.5.1 && git push --tags`) builds optimized release binaries for 4 targets (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-apple-darwin`) and publishes two archives per target:
1. `eling-<target>.<zip|tar.gz>`: Antigravity plugin folder (`plugin.json`, `hooks.json`, `rules/AGENTS.md`).
2. `eling-cli-<target>.<zip|tar.gz>`: Centralized `bin/eling`, `integrations/`, `README.md`, and `LICENSE`.
3. Agent skill: installed directly from [`skills/eling/`](../skills/eling/) via `npx skills@latest add withabdul/eling`.

---

## 6. Contributing Guidelines

1. **Preserve Core Invariants**: Never weaken scope pre-filtering, verifier-gated shared writes, lineage repair on forget/supersede, or fail-open provider behavior.
2. **Keep Modules Focused**: Split changes by pipeline responsibility rather than creating monolithic files; place unit tests in module-local `tests.rs` submodules.
3. **Update Domain Docs**: When introducing new domain concepts, CLI flags, MCP parameters, or environment variables, update [`GLOSSARY.md`](../GLOSSARY.md) and the corresponding guide in `docs/`.
4. **Verify Before Opening a PR**: Run `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets`.
