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

> **Long-term memory for AI coding agents.** Eling is one Rust binary with one local SQLite database. It works with Antigravity, Codex CLI, Cursor, OpenCode, and Hermes Agent.

*Eling* is Javanese for *"to remember / stay mindful"*. Your agent forgets everything when a session ends. Eling keeps your rules, decisions, and past conversations, and gives the relevant parts back when they are necessary.

- **Private:** memory stays on your computer. No account or cloud service is necessary.
- **Free to write:** Eling saves conversations without a call to an AI model.
- **Shared between agents:** tell Codex something today, and Cursor knows it tomorrow.
- **You stay in control:** you can review, correct, or permanently delete each memory.

**Contents:** [Quick Start](#quick-start) · [Everyday Use](#everyday-use) · [Features](#features) · [How It Works](#how-it-works) · [Optional Setup](#optional-setup) · [Configuration](#configuration) · [Benchmarks](#benchmarks) · [Documentation](#documentation) · [Development](#development)

---

## Quick Start

### 1. Install Eling

**macOS / Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex
```

This installs the `eling` command in `~/.eling/bin/` and adds it to your `PATH`. Run it again to upgrade. It does not change your saved memory. If you used Codex with `v0.6.1` or earlier, also [update the Codex hooks](docs/integrations.md#3-codex-cli). Open a new terminal, then check the installation:

```bash
eling --version
```

For version pinning, manual archives, source builds, and uninstallation, see [Getting Started](docs/getting-started.md).

### 2. Connect Your Agent

Choose your agent. This adds the hooks that save and recall memory automatically:

```bash
eling integrations install codex        # or: antigravity, cursor, opencode, hermes, all
```

Then install the skill, so that the agent knows how to use the `eling` command:

```bash
npx skills@latest add withabdul/eling
```

Restart your agent. In Codex CLI, also open `/hooks` and approve the Eling hooks. For details about each agent, see [Harness Integrations](docs/integrations.md).

### 3. Try It

Tell your agent:

> Remember: always use bun instead of npm

Start a new session and ask which package manager to use. You can also look at the memory yourself:

```bash
eling recall "package manager"
```

---

## Everyday Use

### In Chat

Start a message with one of these phrases, in English or Indonesian. Eling applies it immediately.

| To do this | English | Indonesian |
|---|---|---|
| **Save a rule** | `Remember: ...`, `Always ...`, `Never ...`, `From now on, ...` | `Ingat: ...`, `Selalu ...`, `Jangan pernah ...`, `Mulai sekarang, ...` |
| **Save a preference** | `I prefer ...`, `My preference is ...` | `Saya lebih suka ...`, `Aku lebih suka ...` |
| **Delete a memory** | `Forget ...`, `Delete memory ...` | `Lupakan ...`, `Hapus memori ...` |

Questions such as *"Remember when...?"* or *"Ingat kapan...?"* do not create rules. The [complete phrase list](docs/getting-started.md#3-remember-and-forget-in-chat) is in the guide.

### In the Terminal

```bash
eling remember "Always use bun runtime"        # save a rule
eling recall "primary database"                # search by meaning and keywords
eling grep "ECONNREFUSED*"                     # search for exact text
eling timeline --limit 20                      # show recent history
eling review list                              # show memories that need your decision
eling forget "temporary staging token"         # delete permanently
eling status                                   # show database and settings
eling update                                   # install the latest version
```

See the [CLI Reference](docs/cli-and-mcp.md) for all commands and flags.

---

## Features

### Core & Privacy

| Feature | What It Does |
|---|---|
| **Local-First & Private** | Keeps all memories on your own machine in a single local database — no cloud account, external server, or vendor lock-in required. |
| **Offline-Ready & Zero Write Cost** | Saves conversations and outcomes instantly without calling an AI model, avoiding extra API fees and slowdowns. |
| **Lightweight & Zero-Daemon** | Runs as a single lightweight app with one-command setup and built-in updates — no Docker containers, heavy databases, or always-on background services necessary. A shared server is optional. |

### Memory & Recall

| Feature | What It Does |
|---|---|
| **Persistent Rules & Preferences** | Automatically keeps your coding rules and personal preferences pinned where your AI assistant reliably sees and follows them. |
| **Natural Chat Memory (EN & ID)** | Tell your assistant to remember, prefer, or forget something directly in normal English or Indonesian conversation. |
| **High-Accuracy Recall** | Finds both broad past discussions and exact details like error codes, file paths, or project decisions — even across long timelines. |
| **Focused Context** | Shortens long past dialogues to what you said plus the most relevant assistant replies, so recall uses fewer tokens. |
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
| **Cross-Agent Shared Memory** | Shares one unified memory across Antigravity, Codex CLI, Cursor, OpenCode, and Hermes Agent so switching tools does not reset what your assistant knows. |
| **Project Isolation & Team Spaces** | Keeps memories separated per project by default, while letting teams share curated project knowledge without mixing in private personal notes. |
| **Optional Shared Server** | Lets several machines or trusted teammates use one memory database through `eling serve` or the Docker image. |
| **Conflict Detection & Provenance** | Tracks who recorded each fact and when. If two memories disagree, both sides are shown clearly instead of silently overwriting one with the other. |
| **Memory Safety & Anti-Poisoning** | Protects shared knowledge from bad or injected instructions by verifying critical rules and team facts before they take effect. |
| **Secret Redaction** | Masks detected API keys, passwords, and tokens before they are stored, and can clean older records. |

---

## How It Works

1. **Save everything.** Each conversation turn and verified command result goes into a local database word for word, without an AI call.
2. **Keep rules visible.** Your rules and preferences go into a short `AGENTS.md` file (maximum 180 lines) that the agent reads at the start of each session.
3. **Recall what is relevant.** For each message, Eling combines keyword search, optional semantic search, and links between related entities. It then adds only the best results to the prompt.
4. **Clean up in the background.** A short process called *sleep* changes "yesterday" to a real date, groups related notes, removes noise, and then stops.
5. **Delete completely.** `Forget` removes a topic from the history, all search indexes, and `AGENTS.md`.

<details>
<summary><strong>Technical diagram</strong></summary>

```mermaid
flowchart TD
    In["User Turn / Tool Outcome"] --> Write["Write Path (Zero-LLM, <5 ms)"]
    Write --> L0["L0: Immutable Verbatim Ledger\nSQLite WAL + ISO-8601 + SHA-256 + scope_uri"]
    L0 --> FTS["FTS5 BM25 Index"]
    L0 --> VEC["Local Dense Vectors\n(Ollama / OpenAI / ONNX)"]
    L0 --> GRAPH["Entity & Link Micro-Graph\n(memory_entities + memory_links)"]

    L0 -. "Off-Path One-Shot Sleep\n(PID+TTL Lease)" .-> Sleep["Sleep Consolidator\nAnchor Dates • RSPM Failures • Fold Notes • Decay • Backfill Vectors"]
    Sleep --> Rules["Static Standing Rules\nrules/AGENTS.md (<=180 lines)"]
    Sleep --> L1["L1: Curated Memory Items\nsupersedes_id • source_event_ids • status"]

    Query["Query / PreInvocation Hook"] --> RRF["3-Path Hybrid Recall + RRF (k=20)\n+ SQE + Literal Grep Fallback + Near-Dedupe"]
    FTS & VEC & GRAPH & L1 --> RRF
    Rules & RRF --> Render["Chronological Context Renderer\nStanding Rules -> Evidence -> Contested -> Recent -> Guardrail"]
```

</details>

To learn more, read [Architecture](docs/architecture.md) and [Retrieval & Sleep Pipeline](docs/retrieval-and-sleep.md).

---

## Optional Setup

### Semantic Search

Eling works well with keyword search only. To also find text with a similar meaning, add a local embedding model:

```bash
eling embed install ollama          # or: llama-server, openai-compatible
eling embed status
eling sleep --reembed               # index the memories that you already have
```

See [Embedding Providers](docs/configuration.md#2-embedding-providers).

### Team Spaces

A space keeps project memory apart from your personal memory. Run this in the project folder:

```bash
eling space init acme
```

New memories go to `acme`, and recall reads both `acme` and `personal`. See [Spaces & Governance](docs/spaces-and-governance.md).

### One Memory for Several Machines

Run a server on one machine:

```bash
export ELING_SERVER_TOKEN="$(openssl rand -hex 32)"
eling serve                         # or: docker compose up -d --build
```

By default, the server listens on `127.0.0.1:8787` only. To reach it from other machines, use a TLS proxy, a VPN, or an SSH tunnel, or change `ELING_SERVER_BIND` (`ELING_PUBLISH` for Docker).

Then set `ELING_SERVER_URL` and the same `ELING_SERVER_TOKEN` on each client. The CLI and hooks use the server automatically.

> Each person who has the token can read and write every space, and the server does not provide TLS. Read [Shared Server & Docker](docs/server.md) before you make it available to other machines.

---

## Configuration

No configuration is necessary. These are the settings that people change most:

| Variable | Default | Purpose |
|---|---|---|
| `ELING_DB_PATH` | `~/.eling/memory.db` | Database location |
| `ELING_SPACE` | `personal` | Active space |
| `ELING_AUTHOR` | OS user name | Name that Eling records for your memories |
| `ELING_EMBED_PROVIDER` | `none` | Semantic search provider |
| `ELING_LLM_PROVIDER` | `heuristic` | Optional AI model for background cleanup |
| `ELING_REDACT` | `true` | Mask passwords, tokens, and keys before saving |
| `ELING_SERVER_URL` | *(unset)* | Use a shared server |

You can also use `~/.eling/config.json` and a project `.eling.json`. See [Configuration & Troubleshooting](docs/configuration.md) for all settings.

---

## Benchmarks

| Benchmark | What it measures | Hybrid search | Keyword search only |
|---|---|---:|---:|
| **LongMemEval-S** (500 questions) | Correct session in the top 5 | **99.6%** | **98.0%** |
| **LoCoMo** (1,536 questions) | Correct evidence in the top 10 | **97.7%** | **96.1%** |
| **LongMemEval-S end-to-end** | Correct final answer | **92.2%** | – |
| **Recall speed** (LoCoMo, CI CPU) | Median time | **51 ms** | **10 ms** |

Retrieval does not use an AI model. End-to-end accuracy also depends on the model that writes the answer. See [Benchmarks](docs/benchmarks/README.md) for the method, raw results, and a comparison with MemPalace, Mem0, and Supermemory.

---

## Documentation

| I want to... | Read |
|---|---|
| Install Eling and learn the basics | [Getting Started](docs/getting-started.md) |
| Connect a coding agent | [Harness Integrations](docs/integrations.md) |
| Change settings or fix a problem | [Configuration & Troubleshooting](docs/configuration.md) |
| Find a command or flag | [CLI & MCP Reference](docs/cli-and-mcp.md) |
| Use Eling with a team | [Spaces & Governance](docs/spaces-and-governance.md) |
| Run a shared server | [Shared Server & Docker](docs/server.md) |
| Understand the internals | [Architecture](docs/architecture.md) · [Retrieval & Sleep](docs/retrieval-and-sleep.md) |
| Look up a term | [Glossary](GLOSSARY.md) |

---

## Development

```bash
git clone https://github.com/withabdul/eling.git
cd eling
cargo build --release
cargo test --all-targets
```

Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request. Tests, benchmarks, and the release process are in [Development & Benchmarks](docs/development.md). Planned work is in the [Roadmap](ROADMAP.md). Report security problems as described in [SECURITY.md](SECURITY.md).

---

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (see [NOTICE](NOTICE)). Copyright (c) 2026 `withabdul`.
