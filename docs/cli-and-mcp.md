# CLI & MCP Reference

Eling exposes its centralized memory engine primarily through the `eling` CLI (`src/main.rs`, `src/cli/`), paired with lifecycle hooks (`eling hook`) and the `eling` skill (`npx skills@latest add withabdul/eling`, source in [`skills/eling/SKILL.md`](../skills/eling/SKILL.md)). A legacy stdio JSON-RPC 2.0 MCP server (`eling mcp`, `src/mcp/`) remains available as a **deprecated** fallback for non-shell clients.

### Find a Command

| Task | Commands |
|---|---|
| Save | [`remember`](#eling-remember), [`ingest`](#eling-ingest) |
| Search | [`recall`](#eling-recall), [`grep`](#eling-grep), [`timeline`](#eling-timeline) |
| Delete or mask | [`forget`](#eling-forget), [`redact`](#eling-redact) |
| Review and resolve conflicts | [`review`](#eling-review), [`conflicts` and `trust`](#eling-trust--eling-conflicts) |
| Maintain | [`status`](#eling-status), [`sleep`](#eling-sleep), [`rules-sync`](#eling-rules-sync), [`migrate-db`](#eling-migrate-db), [`update`](#eling-update-alias-eling-upgrade) |
| Set up | [`space`](#eling-space), [`embed`](#eling-embed-alias-eling-embedding), [`integrations`](#eling-integrations-alias-eling-integration), [`serve`](#eling-serve) |
| Used by agents, not by people | [`hook`](#eling-hook), [`mcp`](#eling-mcp-deprecated) |

---

## 1. CLI Global Options

These global flags work **before or after** any subcommand and override environment variables and config files:

| Flag | Environment Variable | Default | Description |
|---|---|---|---|
| `--db <PATH>` | `ELING_DB_PATH` | `~/.eling/memory.db` (or `db_path` in `~/.eling/config.json`) | SQLite database file path |
| `--rules-md <PATH>` | `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md`, then `~/.eling/AGENTS.md` | Target path for auto-generated standing rules |
| `--scope <URI>` | `ELING_SCOPE_URI` | Auto-derived `space:<space>/proj:<cwd>` | Explicit Scope URI override (disables auto Read-Merge) |
| `--space <NAME>` | `ELING_SPACE` | `.eling.json` → `~/.eling/config.json` → `personal` | Active space namespace |
| `--author <ID>` | `ELING_AUTHOR` | `.eling.json` → `~/.eling/config.json` → OS user → `me` | Provenance author identifier |

When `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` are set, most commands use a shared server instead of the local database. See [Shared Server & Docker](server.md#command-support) for the list.

---

## 2. CLI Subcommands

### `eling ingest`

Append a verbatim raw event to the `L0` ledger (`zero-LLM` write). Prints the stored `MemoryEvent` JSON.

```bash
eling ingest [OPTIONS] [<TEXT> | -]
```

| Flag | Default | Description |
|---|---|---|
| `--author <ID>` | Resolved author | Override event `author_id` (global flag) |
| `--role <ROLE>` | Inferred from author | Actor role: `user`, `assistant`, `tool`, `tool_error`, `system` |
| `--session <ID>` | `cli-session` | Session or conversation identifier |
| `--occurred-at <ISO-8601>` | Current UTC time | Explicit event timestamp |
| `--verified` | `false` | Marks event as `user_confirmed` instead of `unverified` |
| `--no-redact` | `false` | Store the text without secret masking (local mode only) |
| `--stdin` | `false` | Read verbatim text from `stdin` (or pass `-` as `<TEXT>`) |

### `eling remember`

Store an active `user_confirmed` curated `L1` item (`standing_rule`, `preference`, or `semantic_fact`) immediately with Deterministic CRT conflict handling and atomic `AGENTS.md` sync.

```bash
eling remember [OPTIONS] [<CONTENT> | -]
```

| Flag | Default | Description |
|---|---|---|
| `--item-type <TYPE>` | `standing_rule` | Item type: `standing_rule`, `preference`, or `semantic_fact` |
| `--author <ID>` | Resolved author | Override provenance `author_id` (global flag) |
| `--session <ID>` | `cli-session` | Session or conversation identifier |
| `--no-redact` | `false` | Store the content without secret masking (local mode only) |
| `--stdin` | `false` | Read content from `stdin` (or pass `-` as `<CONTENT>`) |
| `--json` | `false` | Print structured `RememberOutcome` JSON (`item`, `superseded_id`, `contested_with_id`, `kept_existing`) |

### `eling recall`

Run 3-path hybrid recall (FTS5 + dense vectors + entity graph + SQE + literal fallback + temporal boost).

```bash
eling recall [OPTIONS] <QUERY>
```

| Flag | Default | Description |
|---|---|---|
| `--author-filter <ID>` | *(none)* | Restrict results to one author |
| `--no-merge` | `false` | Search only `write_scope` instead of all `read_scopes` |
| `--all-projects` | `false` | Widen read scopes to `space:<space>/proj:*` across all projects in active space(s) |
| `--read-scope <URI\|SPACE>` | *(none)* | Repeatable Scope URI or space name to Read-Merge explicitly |
| `--as-of <ISO-8601>` | *(none)* | Point-in-time historical recall (time-travel) |
| `--limit <N>` | `10` | Maximum number of ranked results |
| `--recent <N>` | `3` | Number of recent raw turns to include |
| `--full` / `--no-focus` | `false` | Print complete dialogues instead of focused context |
| `--max-assistant-turns <N>` | `8` (or `ELING_CONTEXT_MAX_ASSISTANT_TURNS`) | Assistant turns to keep in focused context |
| `--max-context-chars <N>` | no limit (or `ELING_CONTEXT_MAX_CHARS`) | Character budget for focused context |
| `--json` | `false` | Print structured `RecallResult` JSON instead of rendered prompt blocks |

### `eling grep`

Exact literal or `*` glob search over raw verbatim `L0` events. Ideal for error codes, file paths, and code symbols.

```bash
eling grep [OPTIONS] <PATTERN>
```

| Flag | Default | Description |
|---|---|---|
| `--no-merge` | `false` | Search only `write_scope` |
| `--all-projects` | `false` | Search across all projects (`space:<space>/proj:*`) in active space(s) |
| `--read-scope <URI\|SPACE>` | *(none)* | Repeatable Scope URI or space name to Read-Merge explicitly |
| `--case-sensitive` | `false` | Enable case-sensitive matching |
| `--limit <N>` | `20` | Maximum matches to return |
| `--json` | `false` | Print matching `MemoryEvent[]` JSON |

### `eling forget`

Transactionally scrub matching `L0` events, dependent `L1` items (with lineage repair), FTS5 rows, vectors, graph links, and sync `AGENTS.md`. Prints `ForgetReport` JSON.

```bash
eling forget <QUERY>
```

### `eling redact`

Find and mask credentials that are already stored in events and items. The default is a dry-run. `--apply` changes the records in place, updates the FTS5 indexes, clears stale vectors, and syncs `AGENTS.md`.

```bash
eling redact [--dry-run | --apply] [--all-scopes] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--json]
```

### `eling timeline`

Inspect chronological verbatim `L0` events as JSON.

```bash
eling timeline [OPTIONS]
```

| Flag | Default | Description |
|---|---|---|
| `--author-filter <ID>` | *(none)* | Filter events by `author_id` |
| `--no-merge` | `false` | Restrict to `write_scope` |
| `--all-projects` | `false` | Inspect across all projects (`space:<space>/proj:*`) in active space(s) |
| `--read-scope <URI\|SPACE>` | *(none)* | Repeatable Scope URI or space name to Read-Merge explicitly |
| `--since <ISO-8601>` | *(none)* | Inclusive lower timestamp bound |
| `--until <ISO-8601>` | *(none)* | Inclusive upper timestamp bound |
| `--limit <N>` | `25` | Maximum events to return |

### `eling status`

Inspect database path and size, `AGENTS.md` presence, active scope/author context, configured embed/LLM/decision providers, and event/item/vector counts for both active scopes and the entire database.

```bash
eling status [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--json]
```

### `eling sleep`

Run a lease-guarded one-shot consolidation cycle manually.

```bash
eling sleep [OPTIONS]
```

| Flag | Default | Description |
|---|---|---|
| `--batch-limit <N>` | `100` | Maximum unconsolidated events to process |
| `--reembed` | `false` | Clear stored vectors and backfill up to `10,000` records with active model/dims |
| `--semantic-dedup` | `false` (or `ELING_SLEEP_SEMANTIC_DEDUP`) | Enable cosine-similarity deduplication across active items |
| `--llm-fold` | `false` (or `ELING_SLEEP_LLM_FOLD`) | Enable LLM-assisted summarization for same-day episodic note clusters |
| `--json` | `false` | Print `SleepReport` JSON |

### `eling review`

Manual curation workflow for unverified and contested items.

```bash
eling review list [--status review|unverified|contested|active|all] [--item-type <TYPE>] [--author-filter <ID>] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--limit 25] [--json]
eling review inspect <ID> [--json]
eling review approve <ID> [--content <TEXT>] [--item-type <TYPE>] [--json]
eling review edit <ID> [--content <TEXT>] [--item-type <TYPE>] [--verified true|false] [--json]
eling review reject <ID> [--purge] [--json]
eling review resolve <WINNER_ID> [--loser <ID> ...] [--content <TEXT>] [--json]
```

Supported `--item-type` values: `standing_rule`, `preference`, `semantic_fact`, `procedural_skill`, `episodic_note`.

### `eling rules-sync`

Regenerate `AGENTS.md` from active standing rules and preferences (target: `--rules-md`, see [global options](#1-cli-global-options)).

```bash
eling rules-sync
```

### `eling migrate-db`

Import an older per-plugin SQLite database into the active centralized database (`~/.eling/memory.db`) transactionally.

```bash
eling migrate-db <SOURCE_DB_PATH> [--rewrite-legacy-scope]
```

- `--rewrite-legacy-scope`: Rewrites `user:me/...` scopes to `space:personal/...`.

### `eling space`

Inspect or initialize workspace spaces:

```bash
eling space show
eling space list
eling space init <NAME> [--project <SLUG>] [--read-space <SPACE> ...] [--author <ID>]
```

### `eling trust` & `eling conflicts`

```bash
eling trust [--limit 50]
eling conflicts [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--limit 25]
```

### `eling hook`

Lifecycle hook entry point invoked by coding-agent harnesses (reads JSON payload from `stdin`, writes harness-specific JSON response to `stdout`):

```bash
eling hook [--harness antigravity|codex|cursor|hermes] <session-start|pre-invocation|stop|post-tool-use>
```

### `eling embed` (alias: `eling embedding`)

Configure the embedding provider in `~/.eling/config.json`. `ELING_EMBED_*` variables have priority.

```bash
eling embed install [ollama|llama-server|openai-compatible] [OPTIONS]
eling embed status [--json]
eling embed uninstall [--json]
```

| `install` Flag | Description |
|---|---|
| `--model <MODEL>` | Model name (default `embeddinggemma-2`) |
| `--hf-model <SPEC>` | GGUF model for the `llama-server` launcher |
| `--url <URL>` | Base URL (required for `openai-compatible`) |
| `--api-key <KEY>` | Bearer token for the endpoint |
| `--dims <N>` | Matryoshka dimension |
| `--timeout-ms <MS>` | Query timeout |
| `--no-pull` | Do not run `ollama pull` |
| `--json` | Print structured JSON |

### `eling integrations` (alias: `eling integration`)

Install the embedded harness templates. See [Harness Integrations](integrations.md).

```bash
eling integrations list [--json]
eling integrations install <hermes|antigravity|codex|cursor|opencode|all>... [--force] [--no-config] [--json]
eling integrations uninstall <TARGET>... [--no-config] [--json]
```

- `--force` replaces existing files, including a custom `hooks.json`.
- `--no-config` does not edit the Hermes `config.yaml`.

### `eling serve`

Serve the local database over HTTP for remote clients. Requires `ELING_SERVER_TOKEN` (16 characters minimum).

```bash
eling serve [--bind 127.0.0.1:8787] [--token <TOKEN>]
```

See [Shared Server & Docker](server.md) for the API, Docker setup, and security model.

### `eling update` (alias: `eling upgrade`)

Check for and install prebuilt `eling` CLI releases from GitHub Releases, replacing the currently running executable in place (with safe rename-and-swap on Windows and atomic rename on Unix). When the target release publishes `SHA256SUMS.txt`, the downloaded archive is verified against SHA-256 before extraction (legacy releases without `SHA256SUMS.txt` warn and continue fail-open; mismatched checksums always abort).

```bash
eling update [--check] [--version <TAG>] [--force] [--json] [--repo <OWNER/REPO>]
```

| Flag | Default | Description |
|---|---|---|
| `--check` | `false` | Check for updates without downloading or replacing the binary |
| `--version <TAG>` | `latest` | Install a specific release tag (e.g. `v0.7.0` or `0.7.0`) |
| `--force` | `false` | Reinstall even if already on the target version or newer |
| `--json` | `false` | Print structured `UpdateReport` JSON |
| `--repo <OWNER/REPO>` | `withabdul/eling` (`ELING_REPO`) | Override GitHub repository for release lookups |

### `eling mcp` *(Deprecated)*

> **Deprecated:** `eling mcp` emits a deprecation warning on `stderr` and is no longer bundled in the default Antigravity plugin. Prefer the `eling` CLI together with lifecycle hooks and the `eling` skill (`npx skills@latest add withabdul/eling`).

Start the legacy stdio JSON-RPC 2.0 MCP server:

```bash
eling mcp
```

---

## 3. MCP Server Reference (`eling mcp` — Deprecated)

`eling mcp` serves newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` implementing MCP protocol version `2025-03-26` (`src/mcp/protocol.rs`).

### Supported JSON-RPC Methods

- `initialize` → returns `protocolVersion: "2025-03-26"`, `capabilities: { "tools": {} }`, `serverInfo: { "name": "eling", "version": "0.7.0" }`.
- `ping` → returns `{}`.
- `tools/list` → returns all 8 tool definitions.
- `tools/call` → executes a tool and returns `{ "content": [{ "type": "text", "text": "..." }], "isError": false|true }`.

### Default MCP Scope Behavior

- If `--scope` / `ELING_SCOPE_URI` is set: `default_scope = explicit_scope`, `read_scopes = [explicit_scope]`.
- If `--space` / `ELING_SPACE` or `.eling.json` is detected: uses the resolved project `write_scope` and `read_scopes`.
- Otherwise: defaults to wildcard `space:<space>/proj:*` (and merges `space:personal/proj:*` when `<space> != personal`), allowing one MCP server process to query across all projects in your active space.

### All 8 MCP Tools (`src/mcp/tools.rs`)

#### 1. `memory_search`

Runs 3-path hybrid recall with Read-Merge and renders chronological context blocks (including `[STANDING RULES & ACTIVE PREFERENCES]`).

| Argument | Type | Required | Description |
|---|---|---|---|
| `query` | `string` | **Yes** | Search query text |
| `scope_uri` | `string` | No | Explicit Scope URI filter |
| `space` | `string` | No | Space name filter (e.g. `personal`, `acme`) |
| `read_scopes` | `string[]` | No | List of Scope URIs or space names to Read-Merge |
| `author_id` | `string` | No | Filter by provenance author (also accepts `author`) |
| `as_of` | `string` | No | ISO-8601 point-in-time timestamp |
| `limit` | `integer` | No | Maximum results (`1..50`, default `10`) |
| `recent_turns` | `integer` | No | Recent raw turns to include (`0..10`, default `0`) |

#### 2. `memory_timeline`

Inspects chronological verbatim `L0` events.

| Argument | Type | Required | Description |
|---|---|---|---|
| `scope_uri` | `string` | No | Scope URI filter |
| `space` | `string` | No | Space name filter |
| `read_scopes` | `string[]` | No | Scope URIs or space names to merge |
| `author_id` | `string` | No | Author filter |
| `since` | `string` | No | ISO-8601 lower bound |
| `until` | `string` | No | ISO-8601 upper bound |
| `limit` | `integer` | No | Maximum events (`1..100`, default `20`) |

#### 3. `memory_grep`

Exact substring or `*` glob search on raw `L0` events.

| Argument | Type | Required | Description |
|---|---|---|---|
| `pattern` | `string` | **Yes** | Literal text or `*` glob pattern |
| `scope_uri` | `string` | No | Scope URI filter |
| `space` | `string` | No | Space name filter |
| `read_scopes` | `string[]` | No | Scope URIs or space names to search |
| `case_sensitive` | `boolean` | No | Match exact case (default `false`) |
| `limit` | `integer` | No | Maximum matches (`1..50`, default `20`) |

#### 4. `memory_forget`

Permanently scrubs matching events, derived items (with lineage repair), FTS5 entries, vectors, graph links, and re-syncs `AGENTS.md`.

| Argument | Type | Required | Description |
|---|---|---|---|
| `query` | `string` | **Yes** | Keyword or phrase to forget |
| `scope_uri` | `string` | No | Target Scope URI |
| `space` | `string` | No | Target space name |

#### 5. `memory_ingest`

Appends a verbatim `L0` event (zero-LLM write). Returns the stored `MemoryEvent` JSON.

| Argument | Type | Required | Description |
|---|---|---|---|
| `text` | `string` | **Yes** | Verbatim event text |
| `scope_uri` | `string` | No | Target Scope URI |
| `space` | `string` | No | Target space name |
| `author` / `author_id` | `string` | No | Author identifier (defaults to resolved author) |
| `role` | `string` | No | `user`, `assistant`, `tool`, `tool_error`, `system` |
| `session_id` | `string` | No | Session/conversation ID (default `mcp-session`) |
| `occurred_at` | `string` | No | ISO-8601 timestamp |
| `verified` | `boolean` | No | Marks event `user_confirmed` when `true` (default `false`) |

#### 6. `memory_remember`

Stores an active `user_confirmed` rule, preference, or semantic fact with Deterministic CRT conflict handling and atomic `AGENTS.md` sync.

| Argument | Type | Required | Description |
|---|---|---|---|
| `content` | `string` | **Yes** | Concise standalone statement |
| `item_type` | `string` | No | `standing_rule` (default), `preference`, or `semantic_fact` |
| `scope_uri` | `string` | No | Target Scope URI |
| `space` | `string` | No | Target space name |
| `author_id` | `string` | No | Provenance author ID |
| `session_id` | `string` | No | Session/conversation ID (default `mcp-session`) |

#### 7. `memory_sleep`

Triggers lease-guarded one-shot sleep consolidation and returns `SleepReport` JSON.

| Argument | Type | Required | Description |
|---|---|---|---|
| `scope_uri` | `string` | No | Default Scope URI |
| `space` | `string` | No | Target space name |
| `batch_limit` | `integer` | No | Unconsolidated events to process (`1..500`, default `100`) |
| `reembed` | `boolean` | No | Clear and rebuild all vectors (default `false`) |
| `semantic_dedup` | `boolean` | No | Opt-in semantic item deduplication |
| `llm_fold` | `boolean` | No | Opt-in LLM summarization for folded episodic clusters |

#### 8. `memory_review`

Manual curation interface mirroring `eling review`.

| Argument | Type | Required | Description |
|---|---|---|---|
| `action` | `string` | No | `list` (default), `inspect`, `approve`, `edit`, `reject`, `resolve` |
| `item_id` | `string` | For `inspect`/`approve`/`edit`/`reject` | Target Memory Item ID |
| `winner_id` | `string` | For `resolve` | Winning Memory Item ID |
| `loser_ids` | `string[]` | No | Additional losing item IDs to supersede during `resolve` |
| `content` | `string` | No | Updated or merged content (`approve`, `edit`, `resolve`) |
| `item_type` | `string` | No | Filter (`list`) or new type (`approve`, `edit`): `standing_rule`, `preference`, `semantic_fact`, `procedural_skill`, `episodic_note` |
| `status` | `string` | No | List mode (`review`, `unverified`, `contested`, `active`, `all`) |
| `verified` | `boolean` | No | Set `user_confirmed` (`true`) or `unverified` (`false`) on `edit` |
| `purge` | `boolean` | No | Hard-scrub item instead of soft-delete on `reject` (default `false`) |
| `scope_uri` / `space` / `read_scopes` / `author_id` | `string` / `string[]` | No | Scope and author filters for `list` |
| `limit` | `integer` | No | Max items for `list` (`1..100`, default `25`) |
