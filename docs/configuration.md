# Configuration & Troubleshooting

Eling works without configuration. Use this guide to change a default, add semantic search, or fix a problem.

- **Change a setting:** [Configuration files](#1-configuration-files--precedence) or [environment variables](#3-environment-variables)
- **Add semantic search:** [Embedding providers](#2-embedding-providers)
- **Fix a problem:** [Troubleshooting](#4-troubleshooting--faq)

---

## 1. Configuration Files & Precedence

### Global Config (`~/.eling/config.json`)

Optional user-wide defaults loaded by `load_global_config` (`src/core/config.rs`):

```json
{
  "default_author": "abdul",
  "default_space": "personal",
  "db_path": "/home/abdul/.eling/memory.db",
  "redaction": {
    "enabled": true,
    "allow_values": ["local-dummy-token"],
    "allow_keys": ["CUSTOM_HINT_KEY"],
    "disabled_kinds": []
  },
  "embed": {
    "provider": "ollama",
    "model": "embeddinggemma-2",
    "url": "http://127.0.0.1:11434",
    "timeout_ms": 250
  }
}
```

`eling embed install` writes the `embed` section (optional fields: `api_key`, `dims`). `ELING_EMBED_*` variables have priority. If `ELING_EMBED_PROVIDER` names a different provider, Eling ignores the saved section.

### Workspace Config (`.eling.json`)

Optional per-repository config discovered by walking upward from the current working directory (or hook `workspacePaths[0]` / `cwd`):

```json
{
  "space": "acme",
  "project": "billing-api",
  "read_spaces": ["acme", "personal"],
  "author": "abdul"
}
```

Create it via `eling space init <space> [--project <slug>] [--read-space <space> ...] [--author <id>]`.

### Precedence Rules (Highest to Lowest)

| Setting | Resolution Order |
|---|---|
| **Database Path** | `--db` → `ELING_DB_PATH` → `~/.eling/config.json` (`db_path`) → `~/.eling/memory.db` (fallback `eling.db` if no home dir) |
| **Standing Rules Path** | `--rules-md` → `ELING_RULES_PATH` → `$PLUGIN_ROOT/rules/AGENTS.md` → `~/.eling/AGENTS.md` |
| **Scope URI** | `--scope` → `ELING_SCOPE_URI` → derived `space:<space>/proj:<project>` |
| **Space** | `--space` → `ELING_SPACE` → `.eling.json` (`space`) → `~/.eling/config.json` (`default_space`) → `personal` |
| **Project Slug** | `.eling.json` (`project`) → basename of `cwd` / workspace path → `default` |
| **Author ID** | CLI/tool `--author` → `ELING_AUTHOR` → `.eling.json` (`author`) → `~/.eling/config.json` (`default_author`) → `USER` / `USERNAME` → `me` |

---

## 2. Embedding Providers

The fastest setup is `eling embed install <ollama|llama-server|openai-compatible>`, which saves the settings in `~/.eling/config.json`. Check the result with `eling embed status`. The playbooks below use environment variables instead.

### Keyword Search Only (Default)

```bash
export ELING_EMBED_PROVIDER=none
```

Achieves `98.0% R@5` on LongMemEval-S with sub-millisecond indexing and zero external dependencies.

### Ollama

```bash
ollama pull embeddinggemma-2
export ELING_EMBED_PROVIDER=ollama
export ELING_EMBED_URL=http://127.0.0.1:11434
export ELING_EMBED_MODEL=embeddinggemma-2
export ELING_EMBED_TIMEOUT_MS=250
```

Backfill vectors for existing memories:

```bash
eling sleep --json
```

### `llama-server`

```bash
llama-server -hf unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL --no-mmproj --embeddings --host 127.0.0.1 --port 8080 -c 8192 -b 8192 -ub 8192
```

```bash
export ELING_EMBED_PROVIDER=openai-compatible
export ELING_EMBED_URL=http://127.0.0.1:8080/v1
export ELING_EMBED_MODEL=embeddinggemma-2
export ELING_EMBED_TIMEOUT_MS=300
```

### ONNX in the Eling Process

Build with `--features local-onnx`, then set:

```bash
export ELING_EMBED_PROVIDER=onnx
```

Uses `fastembed`'s `EmbeddingGemma300MQ4` model (`embeddinggemma-300m-q4-onnx`) in-process.

### After You Change the Model or Dimensions

Because `ScopedVectorIndex` filters vectors matching the active query dimension, whenever you switch embedding models or change `ELING_EMBED_DIMS`, clear and rebuild all stored vectors:

```bash
eling sleep --reembed --json
```

For a shared server, change the embedding settings on the server host and restart `eling serve` first. `eling embed` on a client does not change the server.

---

## 3. Environment Variables

### Storage, Rules & Scope

| Variable | Default | Description |
|---|---|---|
| `ELING_DB_PATH` | `~/.eling/memory.db` | Centralized SQLite database file path |
| `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md`, then `~/.eling/AGENTS.md` | Output path for bounded static standing rules |
| `ELING_SCOPE_URI` | Auto-derived | Explicit Scope URI override (disables auto Read-Merge) |
| `ELING_SPACE` | `personal` | Active space slug override |
| `ELING_AUTHOR` | OS user / `me` | Active provenance `author_id` override |
| `ELING_REDACT` | `true` | Enable/disable write-path secret redaction (`0`/`false` to bypass) |
| `ELING_REDACT_ALLOW` | *(unset)* | Comma-separated literal values exempt from redaction |
| `ELING_REDACT_ALLOW_KEYS` | *(unset)* | Comma-separated key names exempt from `env_secret` redaction |
| `ELING_REDACT_DISABLE_KINDS` | *(unset)* | Comma-separated redaction kinds to disable (`private_key`, `connection_string`, `auth_header`, `jwt`, `api_key`, `env_secret`) |

### Focused Context

| Variable | Default | Description |
|---|---|---|
| `ELING_CONTEXT_FOCUS` | `true` | Shorten long dialogues to all user turns plus the most relevant assistant turns (`0`/`off`/`full` to disable) |
| `ELING_CONTEXT_MAX_ASSISTANT_TURNS` | `8` | Maximum number of assistant turns to keep |
| `ELING_CONTEXT_MAX_CHARS` | `0` | Character budget for the context (`0` = no limit) |
| `ELING_CONTEXT_MIN_DIALOGUE_CHARS` | `1200` | Dialogues below this length stay complete |

### Shared Server ([guide](server.md))

| Variable | Default | Description |
|---|---|---|
| `ELING_SERVER_URL` | *(unset)* | Client: base URL of an `eling serve` instance. Turns on remote mode |
| `ELING_SERVER_TOKEN` | *(unset)* | Client and server: shared bearer token (server minimum: 16 characters) |
| `ELING_SERVER_BIND` | `127.0.0.1:8787` | Server: listen address |

### Embedding Provider

| Variable | Default | Description |
|---|---|---|
| `ELING_EMBED_PROVIDER` | `embed.provider` in `~/.eling/config.json`, then `none` | `ollama`, `openai` (or `openai-compatible`), `onnx` / `local-onnx` (requires `--features local-onnx`), or `none` |
| `ELING_EMBED_MODEL` | `embeddinggemma-2` | Model identifier (models containing `gemma` automatically apply EmbeddingGemma task prefixes) |
| `ELING_EMBED_URL` | `http://127.0.0.1:11434` (`ollama`) / `https://api.openai.com/v1` (`openai`) | Base URL for embedding HTTP API |
| `ELING_EMBED_API_KEY` | *(unset)* | Optional Bearer token for OpenAI-compatible endpoints |
| `ELING_EMBED_DIMS` | *(full model dims)* | Optional Matryoshka truncation dimension (e.g. `256`, `512`, `768`); vectors are re-normalized after truncation |
| `ELING_EMBED_TIMEOUT_MS` | `150` (hook / fail-open), `15000` (strict) | Query embedding timeout budget in milliseconds |
| `ELING_SLEEP_EMBED_TIMEOUT_MS` | `max(ELING_EMBED_TIMEOUT_MS, 15000)` | Timeout budget (ms) for batch document embedding during `eling sleep` |

### Sleep Consolidation LLM

| Variable | Default | Description |
|---|---|---|
| `ELING_LLM_PROVIDER` | `heuristic` | `heuristic` (zero-API), `gemini`, or `openai` (`openai-compatible`) |
| `ELING_LLM_MODEL` | `gemini-2.5-flash-lite` (`gemini`) / `gpt-4o-mini` (`openai`) | Model used for off-path sleep extraction and optional cluster folding |
| `ELING_LLM_URL` | Provider default | Optional custom API base URL |
| `ELING_LLM_API_KEY` | Falls back to `GEMINI_API_KEY`, then `OPENAI_API_KEY` | API key for sleep LLM calls (falls back to `heuristic` if missing) |
| `ELING_LLM_TIMEOUT_MS` | `20000` | Request timeout budget in milliseconds |

### System One Decisions API

| Variable | Default | Description |
|---|---|---|
| `ELING_DECISION_PROVIDER` | `heuristic` | `heuristic` (zero-API), `gemini`, `jev`, or `http` |
| `ELING_DECISION_MODEL` | `gemini-decision-1` / `jev-latest` / `default` | Model name sent to Decisions API |
| `ELING_DECISION_URL` | Provider default | Base URL (required for `http`) |
| `ELING_DECISION_API_KEY` | Falls back to `GEMINI_API_KEY` (`gemini`) or `JEV_API_KEY` (`jev`) | API key / optional Bearer token |
| `ELING_DECISION_TIMEOUT_MS` | `5000` | Timeout budget in ms (fails open to `heuristic`) |
| `ELING_DECISION_PREINVOCATION_FILTER` | `false` | Opt-in `PreInvocation` recall candidate filter/reranker (`1`/`true`/`yes`/`on`) |

### Sleep Consolidation Tuning

| Variable | Default | Description |
|---|---|---|
| `ELING_SLEEP_WATERMARK_TOKENS` | `15000` | Unconsolidated token count that triggers detached sleep on `Stop` |
| `ELING_SLEEP_SEMANTIC_DEDUP` | `false` | Opt-in semantic deduplication across embedded active items during sleep |
| `ELING_SLEEP_SEMANTIC_DEDUP_THRESHOLD` | `0.88` | Cosine similarity threshold for semantic deduplication (clamped `0.50..0.999`) |
| `ELING_SLEEP_LLM_FOLD` | `false` | Opt-in LLM summarization for same-day episodic note clusters |

---

## 4. Troubleshooting & FAQ

### `eling` is not recognized by my coding agent
- Confirm `~/.eling/bin` (or `%USERPROFILE%\.eling\bin`) is on your **system/user `PATH`** (not only a temporary terminal session) and restart your IDE/agent so it inherits the updated `PATH`.
- Verify with `eling --version`.

### Recall returns no dense matches even with Ollama / `llama-server` running
1. Run `eling embed status`. Check that the provider is not `none` and `ELING_EMBED_URL` points to the right host/port (`http://127.0.0.1:11434` for Ollama; `http://127.0.0.1:8080/v1` for `llama-server`).
2. Check timeout budget: local CPU embeddings may take >150 ms on cold start. Raise `ELING_EMBED_TIMEOUT_MS=400`.
3. Run `eling sleep --json` and inspect `vectors_backfilled`. Remember Eling is zero-LLM/zero-embed on the write path — document vectors are populated during `sleep`.

### `eling sleep` returned `acquired_lease: false`
Another `eling sleep` worker holds the active `sleep_consolidator` lease (`TTL = 180s`). Wait for it to finish; if the previous process crashed, Eling automatically reclaims the lease once the PID is no longer alive.

### A standing rule I mentioned in chat did not get promoted in a team space
In shared spaces (`space:<team>/...`), `standing_rule`, `semantic_fact`, and `procedural_skill` require `user_confirmed` or `tool_verified` status. Use a fast-path directive (`Remember: ...` / `Always ...`), `eling ingest --verified`, `memory_remember`, or promote the item via `eling review approve <id>`.

### Two team rules conflict and neither overwrote the other
Deterministic CRT marks overlapping cross-author claims within `|Δscore| < 0.12` as `CONTESTED` to prevent silent data loss. Run `eling conflicts` or `eling review list --status contested`, inspect with `eling review inspect <id>`, and settle with `eling review resolve <winner_id>`.

### A command says it "needs direct database access"
`ELING_SERVER_URL` is set, so the CLI is in remote mode. Run the command on the server host with `ELING_SERVER_URL` unset. See [command support](server.md#command-support).

### `eling server returned 401`
`ELING_SERVER_TOKEN` on the client is not the same as the token on the server. Restart your coding agent after you change it.

### Where are my logs or warnings?
Eling writes operational warnings (fail-open embedding timeouts, invalid hook payloads, LLM fallbacks) to `stderr` so `stdout` always stays clean JSON for hooks and JSON-RPC for MCP.
