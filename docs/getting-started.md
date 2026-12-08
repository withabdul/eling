# Getting Started

This guide walks you through installing `eling`, verifying your centralized memory store, running your first memory operations via CLI and natural chat, and migrating older per-plugin databases.

---

## 1. Prerequisites

- **Prebuilt binaries**: No runtime dependencies required. SQLite (`rusqlite` with `bundled` feature) is statically linked into the single `eling` executable.
- **Building from source**: Rust `1.85+` toolchain (`rustup`, `cargo`).
- **Optional semantic embeddings**: Any local [Ollama](https://ollama.com) instance, OpenAI-compatible embedding endpoint (such as `llama-server` with `embeddinggemma-2`), or the compile-time `--features local-onnx` flag. Eling works **fully offline out of the box** in FTS5-only mode (`ELING_EMBED_PROVIDER=none`).

---

## 2. Installation

### Option A: One-Command Setup Script (Recommended)

Use [`install.sh`](../install.sh) (macOS / Linux) or [`install.ps1`](../install.ps1) (Windows PowerShell) to download the release binary into `~/.eling/bin/`, add it to your `PATH`, and upgrade idempotently without touching `~/.eling/memory.db`, `~/.eling/config.json`, or `~/.eling/AGENTS.md`.

**macOS / Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex
```

#### Optional Setup: Harnesses, `eling` Skill, and EmbeddingGemma 2

Pass flags when running the downloaded script (or set `ELING_*` environment variables when piping to `sh` / `iex`). Running `sh install.sh` or `.\install.ps1` directly in an interactive terminal without optional flags also offers short opt-in prompts.

| Feature | `install.sh` Flag | `install.ps1` Param | Piped Env Var | Description |
|---|---|---|---|---|
| **Pinned version** | `--version v0.5.2` | `-Version v0.5.2` | `ELING_VERSION` | Install a specific release tag (default: `latest`) |
| **Install directory** | `--install-dir <DIR>` | `-InstallDir <DIR>` | `ELING_INSTALL_DIR` | Override `~/.eling` (`%USERPROFILE%\.eling`) |
| **Harness wiring** | `--harness <LIST>` | `-Harness <LIST>` | `ELING_HARNESS` | Comma-separated: `antigravity`, `codex`, `cursor`, `opencode`, `all`, `none` |
| **Agent skill** | `--with-skill` | `-WithSkill` | `ELING_WITH_SKILL=1` | Runs `npx skills@latest add withabdul/eling` (falls back to `bunx`) |
| **EmbeddingGemma 2** | `--embed [ollama\|llama-server]` | `-WithEmbed` / `-Embed <MODE>` | `ELING_EMBED` | `ollama` (default): pulls `embeddinggemma-2` + sets `ELING_EMBED_*`; `llama-server`: configures `openai-compatible` + creates `eling-embed-server` helper for `unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL` |
| **Custom embed model** | `--embed-model <MODEL>` | `-EmbedModel <MODEL>` | `ELING_EMBED_MODEL` | Override Ollama model tag or Hugging Face GGUF spec |
| **Skip PATH edits** | `--no-modify-path` | `-NoModifyPath` | `ELING_NO_MODIFY_PATH=1` | Do not modify shell profiles or Windows User `PATH`/env vars |
| **Non-interactive** | `-y` / `--yes` | `-Yes` | `ELING_YES=1` | Skip TTY interactive prompts |
| **Uninstall** | `--uninstall` | `-Uninstall` | `ELING_UNINSTALL=1` | Removes `bin/`, `integrations/`, and `PATH` entry while preserving `memory.db`, `config.json`, and `AGENTS.md` |

**Examples:**

```bash
# macOS / Linux: CLI + Antigravity + skill + EmbeddingGemma 2 (Ollama)
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh \
  | ELING_HARNESS=antigravity ELING_WITH_SKILL=1 ELING_EMBED=ollama sh

# macOS / Linux: CLI + Unsloth EmbeddingGemma 2 GGUF helper (llama-server)
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh \
  | ELING_EMBED=llama-server sh

# Uninstall without deleting memory.db or config.json
curl -fsSL https://raw.githubusercontent.com/withabdul/eling/main/install.sh \
  | ELING_UNINSTALL=1 sh
```

```powershell
# Windows (PowerShell): CLI + Antigravity + skill + EmbeddingGemma 2 (Ollama)
$env:ELING_HARNESS="antigravity"; $env:ELING_WITH_SKILL="1"; $env:ELING_EMBED="ollama"
irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex

# Windows (PowerShell): Uninstall without deleting memory.db or config.json
$env:ELING_UNINSTALL="1"; irm https://raw.githubusercontent.com/withabdul/eling/main/install.ps1 | iex
```

> **Safe harness wiring:** Existing `~/.gemini/config/plugins/eling/rules/AGENTS.md` files are preserved on upgrade. If `~/.codex/hooks.json` or `~/.cursor/hooks.json` already exists without Eling hooks, the installer writes `hooks.eling.json` alongside it instead of overwriting your custom hooks.

### Option B: Manual Prebuilt Release Archives

Download the release archives matching your OS and architecture from [GitHub Releases](https://github.com/withabdul/eling/releases):

| Platform | Target Triple | Standalone CLI Bundle | Antigravity Plugin Bundle |
|---|---|---|---|
| Windows (x64) | `x86_64-pc-windows-msvc` | `eling-cli-x86_64-pc-windows-msvc.zip` | `eling-x86_64-pc-windows-msvc.zip` |
| Linux (x64) | `x86_64-unknown-linux-gnu` | `eling-cli-x86_64-unknown-linux-gnu.tar.gz` | `eling-x86_64-unknown-linux-gnu.tar.gz` |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `eling-cli-aarch64-apple-darwin.tar.gz` | `eling-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `x86_64-apple-darwin` | `eling-cli-x86_64-apple-darwin.tar.gz` | `eling-x86_64-apple-darwin.tar.gz` |

#### Install the Centralized CLI Binary

Extract `eling-cli-<target>` into `~/.eling/` so the executable lives at `~/.eling/bin/eling` (or `%USERPROFILE%\.eling\bin\eling.exe` on Windows), then add `~/.eling/bin` to your `PATH`.

**macOS / Linux:**

```bash
mkdir -p ~/.eling
tar -xzf eling-cli-<target>.tar.gz -C ~/.eling
export PATH="$HOME/.eling/bin:$PATH"
eling --version
```

**Windows (PowerShell):**

```powershell
New-Item -ItemType Directory -Force -Path "$env:USERPROFILE\.eling" | Out-Null
Expand-Archive -Path .\eling-cli-x86_64-pc-windows-msvc.zip -DestinationPath "$env:USERPROFILE\.eling" -Force
$env:PATH = "$env:USERPROFILE\.eling\bin;$env:PATH"
eling --version
```

> Add `~/.eling/bin` (Unix shell profile) or `%USERPROFILE%\.eling\bin` (Windows User `PATH`) permanently so every coding harness resolves the same centralized `eling` binary.

#### Install Harness Configuration

- **Antigravity**: Extract `eling-<target>.<zip|tar.gz>` so the `eling/` plugin folder is placed at `~/.gemini/config/plugins/eling/`.
- **Codex CLI, Cursor, OpenCode, or generic MCP**: Copy the matching templates from `~/.eling/integrations/`. See [Harness Integrations](integrations.md) for step-by-step setup.

### Option C: Build from Source

```bash
git clone https://github.com/withabdul/eling.git
cd eling
cargo build --release
```

The compiled binary is written to `target/release/eling` (`target\release\eling.exe` on Windows). Copy it into `~/.eling/bin/`.

To compile with embedded local ONNX support (`EmbeddingGemma300MQ4` via `fastembed`):

```bash
cargo build --release --features local-onnx
```

---

## 3. Centralized Storage Layout

By default, every CLI invocation, hook, and MCP server shares one centralized directory under your home folder:

```text
~/.eling/
├── bin/
│   └── eling              # Single executable shared across all harnesses
├── integrations/          # Harness config templates (codex, cursor, opencode, mcp)
├── config.json            # Optional global defaults (default_author, default_space, db_path)
├── memory.db              # Centralized SQLite WAL database (L0, L1, FTS5, vectors, graph)
└── AGENTS.md              # Default rendered standing rules (when PLUGIN_ROOT is unset)
```

When running inside a repository, Eling also searches upward from the current working directory for an optional `.eling.json` workspace config file to determine the active team space and Read-Merge scopes.

Inspect your resolved context in any directory:

```bash
eling space show
```

Example output:

```json
{
  "db_path": "/home/abdul/.eling/memory.db",
  "space": "personal",
  "project": "my-app",
  "write_scope": "space:personal/proj:my-app",
  "read_scopes": [
    "space:personal/proj:my-app"
  ],
  "author_id": "abdul",
  "workspace_config_path": null
}
```

---

## 4. Five-Minute CLI Quickstart

### Step 1: Ingest Verbatim Facts (Zero-LLM Write)

```bash
eling ingest --verified "Migrated primary database from MySQL 8 to PostgreSQL 16 on 2026-05-10"
eling ingest --verified "Production deploy fails with ECONNREFUSED 10.0.4.12:5432 when PgBouncer pool exceeds 200"
```

Every `ingest` call appends an immutable record to `memory_events` (`L0`), updates the `fts_memories` and `fts_chunks` indexes immediately, and returns the stored event JSON in under 5 ms with zero LLM calls.

### Step 2: Run Hybrid Recall

```bash
eling recall "primary database"
```

Eling retrieves matching events and curated items across FTS5 BM25, dense vectors (if configured), and entity graph links, then renders deterministic chronological context blocks:

```text
[RETRIEVED EVIDENCE — CHRONOLOGICAL]
- [RAW | 2026-05-10T09:15:00Z | abdul | space:personal | user_confirmed] Migrated primary database from MySQL 8 to PostgreSQL 16 on 2026-05-10

[VERIFICATION & ABSTENTION GUARDRAIL]
- Prefer the latest ISO-8601 timestamp and active non-superseded facts.
- If claims are marked CONTESTED, surface both viewpoints with their provenance.
- If retrieved evidence does not explicitly support a fact, state that it is not in memory.
```

Add `--json` for structured output, or `--as-of <ISO-8601>` for point-in-time historical recall:

```bash
eling recall --as-of 2026-06-01T00:00:00Z --limit 5 "primary database"
```

### Step 3: Exact Literal & Wildcard Search (`grep`)

For exact error codes, identifiers, or file paths where semantic search is too fuzzy:

```bash
eling grep "ECONNREFUSED*"
```

### Step 4: Consolidate with One-Shot Sleep

Trigger off-path consolidation manually to promote eligible events to `L1` curated items, anchor relative dates, cluster repeated tool failures, fold same-day episodic notes, backfill embeddings (when an embedder is configured), and sync `AGENTS.md`:

```bash
eling sleep --json
```

### Step 5: Inspect Timeline & Permanently Forget

View the chronological `L0` ledger:

```bash
eling timeline --limit 20
```

Hard-scrub sensitive or obsolete information across `L0`, `L1` (including lineage repair), FTS5, vectors, graph links, and `AGENTS.md`:

```bash
eling forget "PgBouncer pool"
```

---

## 5. Fast-Path Directives in Natural Chat (EN + ID)

When Eling lifecycle hooks (`PreInvocation`) are enabled in your coding agent, you do not need CLI commands for day-to-day rules or forgetting. Start a chat message with any supported English or Indonesian trigger prefix:

| Action | English Triggers | Indonesian Triggers | Runtime Behavior |
|---|---|---|---|
| **Store `standing_rule`** | `Remember:`, `Remember that ...`, `Remember to ...`, `Always ...`, `Never ...`, `From now on, ...`, `From now on ...` | `Ingat:`, `Ingat bahwa ...`, `Ingat ya, ...`, `Ingat ya ...`, `Selalu ...`, `Jangan pernah ...`, `Mulai sekarang, ...`, `Mulai sekarang ...` | Stores a `user_confirmed` rule immediately, resolves overlaps via Deterministic CRT, and atomically updates `AGENTS.md`. |
| **Store `preference`** | `I prefer ...`, `My preference is ...` | `Saya lebih suka ...`, `Aku lebih suka ...` | Stores a `user_confirmed` preference, supersedes older matching preferences on the same topic, and syncs `AGENTS.md`. |
| **Hard-Scrub `forget`** | `Forget ...`, `Forget about ...`, `Forget that ...`, `Delete memory ...`, `Delete memory about ...`, `Remove memory ...`, `Remove memory about ...`, `Erase memory ...` | `Lupakan ...`, `Lupakan tentang ...`, `Lupakan bahwa ...`, `Hapus memori ...`, `Hapus memori tentang ...`, `Hapus ingatan ...` | Permanently scrubs matching events, dependent items, FTS5 rows, vectors, graph links, and updates `AGENTS.md`. |

**Question Guard:** Messages ending with `?` or starting with question phrases (`Remember when ...`, `Remember what ...`, `Remember where ...`, `Remember who ...`, `Remember how ...`, `Ingat gak ...`, `Ingat nggak ...`, `Ingat tidak ...`, `Ingat kapan ...`) are ignored by the fast-path so normal questions never turn into standing rules.

### Exact Trigger Source ([`src/core/fast_path.rs#L49-L156`](../src/core/fast_path.rs#L49-L156))

All triggers are matched case-insensitively at the start of the trimmed message in `detect_directive` (`src/core/fast_path.rs`, lines `49–156`):

```rust
const FORGET_PREFIXES: &[&str] = &[
    "forget about ",
    "forget that ",
    "forget ",
    "delete memory about ",
    "delete memory ",
    "remove memory about ",
    "remove memory ",
    "erase memory ",
    "lupakan tentang ",
    "lupakan bahwa ",
    "lupakan ",
    "hapus memori tentang ",
    "hapus memori ",
    "hapus ingatan ",
];

const RULE_PREFIXES: &[(&str, ItemType)] = &[
    ("remember:", ItemType::StandingRule),
    ("remember that ", ItemType::StandingRule),
    ("remember to ", ItemType::StandingRule),
    ("always ", ItemType::StandingRule),
    ("never ", ItemType::StandingRule),
    ("from now on,", ItemType::StandingRule),
    ("from now on ", ItemType::StandingRule),
    ("i prefer ", ItemType::Preference),
    ("my preference is ", ItemType::Preference),
    ("ingat:", ItemType::StandingRule),
    ("ingat bahwa ", ItemType::StandingRule),
    ("ingat ya,", ItemType::StandingRule),
    ("ingat ya ", ItemType::StandingRule),
    ("selalu ", ItemType::StandingRule),
    ("jangan pernah ", ItemType::StandingRule),
    ("mulai sekarang,", ItemType::StandingRule),
    ("mulai sekarang ", ItemType::StandingRule),
    ("saya lebih suka ", ItemType::Preference),
    ("aku lebih suka ", ItemType::Preference),
];

const QUESTION_EXCLUDES: &[&str] = &[
    "remember when ",
    "remember what ",
    "remember where ",
    "remember who ",
    "remember how ",
    "ingat gak ",
    "ingat nggak ",
    "ingat tidak ",
    "ingat kapan ",
];
```

**Extraction rules (`src/core/fast_path.rs:100-156`):**
- `always `, `never `, `selalu `, `jangan pernah `, `i prefer `, `saya lebih suka `, and `aku lebih suka ` keep the **full message** as stored content (`keep_full = true`); all other rule/preference prefixes strip the trigger prefix first.
- Extracted rule/preference text must be at least **4 characters** long; `FORGET_PREFIXES` strip surrounding `"` / `'` quotes and require a non-empty target.

---

## 6. Initializing a Team Space

To isolate project memory into a shared namespace while still reading your personal notes (Write-Single / Read-Merge):

```bash
eling space init acme --author abdul
```

This creates `.eling.json` in the current directory:

```json
{
  "space": "acme",
  "read_spaces": [
    "acme",
    "personal"
  ],
  "author": "abdul"
}
```

See [Spaces, Provenance & Governance](spaces-and-governance.md) for full team workflows, conflict resolution, and manual curation.

---

## 7. Migrating Legacy Per-Plugin Databases

If you previously ran an older version of Eling with a per-plugin SQLite file (e.g., `~/.gemini/config/plugins/eling/eling.db` using `user:me/proj:<slug>` scopes), import it transactionally into `~/.eling/memory.db`:

```bash
eling migrate-db path/to/legacy/memory.db --rewrite-legacy-scope
```

- Opens the source database read-only.
- Deduplicates events by `id`, `idempotency_key`, or `(scope_uri, sha256, occurred_at)`, and skips existing items by `id`.
- Rebuilds `fts_memories` and `fts_chunks` entries automatically and imports entities, links, and vectors.
- Passing `--rewrite-legacy-scope` rewrites `user:me/...` scopes to `space:personal/...`.

---

## Next Steps

- Connect Eling to your AI coding agent: **[Harness Integrations](integrations.md)**
- Enable local semantic embeddings (Ollama, `llama-server`, or ONNX): **[Configuration & Troubleshooting](configuration.md)**
- Understand the internals: **[Architecture](architecture.md)**
