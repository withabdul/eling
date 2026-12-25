# Development & Benchmarks

This guide is for contributors. It starts with build and test commands, then covers the repository layout, contribution rules, releases, and benchmarks.

---

## 1. Building & Feature Flags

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

## 2. Running Tests & Evaluation Harness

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

Unit tests live next to each module in `tests.rs` files (or `tests/` directories). Server and remote client tests are in `src/server/tests.rs` and `src/remote/tests.rs`. They use a loopback port and a temporary database.

---

## 3. Repository Layout

```text
eling/
├── src/                      # Core Rust crate (lib + eling binary)
├── tests/
│   ├── common/               # Shared test helpers
│   ├── core_tests/           # Integration tests (store, retrieval, sleep, hooks, MCP)
│   └── eval_harness/         # 50-case LongMemEval-style eval suite + rule & temporal probes
├── examples/
│   ├── bench_locomo/         # LoCoMo retrieval benchmark runner
│   └── bench_longmemeval/    # Full LongMemEval-S benchmark runner with SQLite embed cache & sharding
├── integrations/             # Templates for Codex CLI, Cursor, OpenCode, Hermes Agent, generic MCP
├── plugin/                   # Antigravity plugin manifest, hooks, and AGENTS.md template
├── skills/eling/             # Agent skill for the `eling` CLI
├── docs/                     # Project documentation and benchmark receipts
├── .github/workflows/        # CI, benchmark, and release workflows
├── Dockerfile                # Image for `eling serve`
├── docker-compose.yml        # Server template with optional embedding sidecars
├── Cargo.toml                # Crate manifest (Rust 1.85+, edition 2021)
└── GLOSSARY.md               # Canonical domain glossary
```

---

## 4. Contributing Guidelines

1. **Preserve Core Invariants**: Never weaken scope pre-filtering, verifier-gated shared writes, lineage repair on forget/supersede, or fail-open provider behavior.
2. **Keep Modules Focused**: Split changes by pipeline responsibility rather than creating monolithic files; place unit tests in module-local `tests.rs` submodules.
3. **Update Domain Docs**: When introducing new domain concepts, CLI flags, MCP parameters, or environment variables, update [`GLOSSARY.md`](../GLOSSARY.md) and the corresponding guide in `docs/`.
4. **Verify Before Opening a PR**: Run `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets`.

---

## 5. CI/CD & Release Packaging

### Continuous Integration ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml))

Runs on every push to `main`/`master` and every pull request:
- `cargo fmt --all -- --check` (Ubuntu)
- `cargo clippy --all-targets -- -D warnings` (Ubuntu, Windows, macOS)
- `cargo test --all-targets` (Ubuntu, Windows, macOS)
- `cargo check --features local-onnx --all-targets` (Ubuntu)
- Installer syntax checks and offline smoke tests for `install.sh` and `install.ps1`
- Parse checks for the JSON, Python, and TypeScript integration templates
- Docker image build and smoke test: `/health`, authentication, write/recall round-trip, and data persistence

### Cross-Platform Releases ([`.github/workflows/release.yml`](../.github/workflows/release.yml))

Tagging a commit (`git tag v0.7.0 && git push --tags`) builds optimized release binaries for 4 targets (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-apple-darwin`), publishes `SHA256SUMS.txt`, and uploads these archives for each target:
1. `eling-<target>.<zip|tar.gz>`: Antigravity plugin folder (`plugin.json`, `hooks.json`, `rules/AGENTS.md`).
2. `eling-cli-<target>.<zip|tar.gz>`: Centralized `bin/eling`, `integrations/`, `README.md`, `LICENSE`, and `NOTICE`.

The same tag also publishes:

- The crate to crates.io (the tag must be equal to the version in `Cargo.toml`).
- A multi-arch image (`linux/amd64`, `linux/arm64`) to `ghcr.io/withabdul/eling` with the tags `<version>`, `<major>.<minor>`, and `latest`.

The agent skill is not part of an archive. Users install it from [`skills/eling/`](../skills/eling/) with `npx skills@latest add withabdul/eling`.

---

## 6. LongMemEval-S Benchmarking (`examples/bench_longmemeval`)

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

### End-to-End QA Evaluation (`--from-receipts` & `--e2e`)

`bench_longmemeval` also supports end-to-end QA answer generation and LongMemEval LLM judging either by replaying precomputed retrieval receipts (`--from-receipts`) or running retrieval and QA inline (`--e2e`):

```bash
# Replay precomputed hybrid retrieval receipts with OpenAI-compatible answer & judge models
export OPENAI_API_KEY="sk-..."

./target/release/examples/bench_longmemeval \
  --dataset path/to/longmemeval_s_cleaned.json \
  --from-receipts docs/benchmarks/longmemeval/receipts/hybrid-receipts.jsonl \
  --limit 500 \
  --qa-top-k 10 \
  --qa-max-context-chars 0 \
  --answer-provider openai-compatible \
  --answer-model gpt-4o-mini \
  --judge-provider openai-compatible \
  --judge-model gpt-4o-2024-08-06 \
  --receipts-out e2e-receipts.jsonl \
  --summary-json e2e-summary.json \
  --summary-md e2e-summary.md \
  --resume
```

```bash
# Replay with native Gemini provider (e.g. gemini-4-hydrogen) and thinkingLevel; use --e2e for inline retrieval + QA
export GEMINI_API_KEY="..."

./target/release/examples/bench_longmemeval \
  --dataset path/to/longmemeval_s_cleaned.json \
  --from-receipts docs/benchmarks/longmemeval/receipts/hybrid-receipts.jsonl \
  --limit 500 \
  --qa-top-k 10 \
  --answer-provider gemini \
  --answer-model gemini-4-hydrogen \
  --answer-thinking-level low \
  --judge-provider gemini \
  --judge-model gemini-4-hydrogen \
  --judge-thinking-level low \
  --llm-delay-ms 200 \
  --receipts-out e2e-receipts.jsonl \
  --summary-json e2e-summary.json \
  --summary-md e2e-summary.md \
  --resume
```

- Pass `--e2e` with `--embed-provider none` (FTS5-only) or `--embed-provider openai-compatible --embed-url http://127.0.0.1:8080/v1 --embed-model embeddinggemma-2 --embed-cache ...` (hybrid) instead of `--from-receipts` to run retrieval and QA in one pass.
- Use `--resume` to skip `question_id` entries already written to `--receipts-out`, and `--answer-url` / `--judge-url` to target custom endpoints.
- Gemini defaults to safe `maxOutputTokens` (`4096` for answerer, `1024` for judge) so reasoning tokens do not starve final answers; override with `--answer-max-tokens` / `--judge-max-tokens` (`0` omits the field), and set `--answer-thinking-level` / `--judge-thinking-level` (`low` | `medium` | `high` | `xhigh`).

Trigger [`.github/workflows/e2e-benchmark.yml`](../.github/workflows/e2e-benchmark.yml) via `workflow_dispatch` with `source_mode` (`replay` | `inline-fts` | `inline-hybrid`), `source_receipts`, `limit`, `shards` (`1..20`), `qa_top_k`, `qa_max_context_chars`, `answer_*` / `judge_*` (including `*_thinking_level` and `*_max_tokens`), `llm_delay_ms`, `hf_model`, and `save_to_docs` (commits `E2E_RESULTS.md`, `e2e-summary.json`, and `e2e-receipts.jsonl` only). The workflow reads these repository secrets:
- `OPENAI_API_KEY`: default key when `answer_provider` or `judge_provider` is `openai-compatible` (with empty custom URL)
- `GEMINI_API_KEY`: default key when `answer_provider` or `judge_provider` is `gemini` (with empty custom URL)
- `ELING_BENCH_ANSWER_API_KEY` / `ELING_BENCH_JUDGE_API_KEY`: optional per-role overrides that take precedence over `OPENAI_API_KEY` and `GEMINI_API_KEY`
