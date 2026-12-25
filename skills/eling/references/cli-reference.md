# Eling CLI Reference

Complete flag reference, output formats, and shell quoting guide for the `eling` CLI.

## Global Flags (Accepted Before or After Any Subcommand)

All root flags have `global = true`, so both placements are valid:

```bash
eling recall --space acme --author abdul "payment gateway"
eling --space acme --author abdul recall "payment gateway"
```

| Flag | Environment Variable | Default | Purpose |
|---|---|---|---|
| `--db <PATH>` | `ELING_DB_PATH` | `~/.eling/memory.db` (or `db_path` in `~/.eling/config.json`) | SQLite database file path |
| `--rules-md <PATH>` | `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md`, then `~/.eling/AGENTS.md` | Target path for auto-generated standing rules |
| `--scope <URI>` | `ELING_SCOPE_URI` | Auto-derived `space:<space>/proj:<cwd>` | Explicit Scope URI override (disables auto Read-Merge) |
| `--space <NAME>` | `ELING_SPACE` | `.eling.json` → `~/.eling/config.json` → `personal` | Active space namespace |
| `--author <ID>` | `ELING_AUTHOR` | `.eling.json` → `~/.eling/config.json` → OS user → `me` | Provenance author identifier |

---

## Write Commands

### `eling remember`

Store an active `user_confirmed` curated L1 item immediately with CRT conflict handling and atomic `AGENTS.md` sync.

```bash
eling remember [--item-type standing_rule|preference|semantic_fact] [--author <ID>] [--session <ID>] [--no-redact] [--stdin] [--json] [<CONTENT> | -]
```

- `--item-type`: `standing_rule` (default), `preference`, or `semantic_fact` (hyphen aliases `standing-rule` and `semantic-fact` are also accepted).
- `--session`: defaults to `cli-session`.
- `--stdin` or `-`: read content from `stdin` (strips leading UTF-8 BOM and trims whitespace).
- `--json`: prints `RememberOutcome`:
  ```json
  {
    "item": { "id": "...", "item_type": "standing_rule", "verification_status": "user_confirmed", "content": "..." },
    "superseded_id": null,
    "contested_with_id": null,
    "kept_existing": false
  }
  ```

### `eling ingest`

Append a verbatim raw event to the L0 ledger (zero-LLM write). Prints `MemoryEvent` JSON.

```bash
eling ingest [--author <ID>] [--role user|assistant|tool|tool_error|system] [--session <ID>] [--occurred-at <ISO-8601>] [--verified] [--no-redact] [--stdin] [<TEXT> | -]
```

- `--verified`: marks event `user_confirmed` instead of `unverified`.
- `--stdin` or `-`: read verbatim text from `stdin`.
- `--role`: inferred from `--author` when omitted.
- `--no-redact`: skip secret masking for this write (also on `remember`; rejected in remote mode).

### `eling forget`

Transactionally scrub matching L0 events, dependent L1 items (with lineage repair), FTS5 rows, vectors, graph links, and re-sync `AGENTS.md`. Prints `ForgetReport` JSON.

```bash
eling forget <QUERY>
```

---

## Read Commands

### `eling recall`

Run 3-path hybrid recall (FTS5 + dense vectors + entity graph + SQE + literal fallback + temporal boost).

```bash
eling recall [--author-filter <ID>] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--as-of <ISO-8601>] [--limit 10] [--recent 3] [--full] [--max-assistant-turns <N>] [--max-context-chars <N>] [--json] <QUERY>
```

- `--as-of`: point-in-time historical recall (time-travel).
- `--no-merge`: search only `write_scope` instead of all `read_scopes`.
- `--all-projects`: widen read scopes to `space:<space>/proj:*` across all projects in the active space(s).
- `--read-scope`: repeatable Scope URI or space name to Read-Merge explicitly.
- `--full` (alias `--no-focus`): print complete dialogues instead of focused context.
- `--max-assistant-turns` / `--max-context-chars`: tune focused context (defaults: 8 turns, no character limit).
- `--json`: print structured `RecallResult` JSON instead of rendered context blocks.

### `eling grep`

Exact literal substring or `*` glob search over verbatim L0 events.

```bash
eling grep [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--case-sensitive] [--limit 20] [--json] <PATTERN>
```

### `eling timeline`

Inspect chronological verbatim L0 events as JSON.

```bash
eling timeline [--author-filter <ID>] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--since <ISO-8601>] [--until <ISO-8601>] [--limit 25]
```

### `eling status`

Inspect database path/size, `AGENTS.md` status, resolved context, configured providers (embed/llm/decision), and event/item/vector counts for both active scopes and the full database.

```bash
eling status [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--json]
```

---

## Curation, Maintenance & Admin Commands

### `eling review`

```bash
eling review list [--status review|unverified|contested|active|all] [--item-type <TYPE>] [--author-filter <ID>] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--limit 25] [--json]
eling review inspect <ID> [--json]
eling review approve <ID> [--content <TEXT>] [--item-type <TYPE>] [--json]
eling review edit <ID> [--content <TEXT>] [--item-type <TYPE>] [--verified true|false] [--json]
eling review reject <ID> [--purge] [--json]
eling review resolve <WINNER_ID> [--loser <ID> ...] [--content <TEXT>] [--json]
```

Supported `--item-type` values in `review`: `standing_rule`, `preference`, `semantic_fact`, `procedural_skill`, `episodic_note`.

### `eling conflicts` & `eling trust`

```bash
eling conflicts [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--limit 25]
eling trust [--limit 50]
```

### `eling sleep`

Run a lease-guarded one-shot consolidation cycle manually.

```bash
eling sleep [--batch-limit 100] [--reembed] [--semantic-dedup] [--llm-fold] [--json]
```

- `--reembed`: clears stored vectors and backfills up to `10,000` records using the active embedding model/dims.
- `--semantic-dedup`: opt-in cosine-similarity deduplication across active items.
- `--llm-fold`: opt-in LLM summarization for same-day episodic note clusters.

### `eling space`

```bash
eling space show
eling space list
eling space init <NAME> [--project <SLUG>] [--read-space <SPACE> ...] [--author <ID>]
```

### `eling redact`

Mask credentials that are already stored. Dry-run by default.

```bash
eling redact [--dry-run | --apply] [--all-scopes] [--no-merge] [--all-projects] [--read-scope <URI|SPACE> ...] [--json]
```

### `eling embed` (alias `embedding`)

```bash
eling embed install [ollama|llama-server|openai-compatible] [--model <M>] [--hf-model <SPEC>] [--url <URL>] [--api-key <KEY>] [--dims <N>] [--timeout-ms <MS>] [--no-pull] [--json]
eling embed status [--json]
eling embed uninstall [--json]
```

After a change of model or dims, run `eling sleep --reembed`. `eling embed` changes only the local machine. For a shared server, change the settings on the server host and restart `eling serve` first.

### `eling integrations` (alias `integration`)

```bash
eling integrations list [--json]
eling integrations install <hermes|antigravity|codex|cursor|opencode|all>... [--force] [--no-config] [--json]
eling integrations uninstall <TARGET>... [--no-config] [--json]
```

- `--force`: replace existing files, including a custom `hooks.json`. Ask the user first.
- Hermes, Antigravity, and OpenCode installs replace their Eling files without `--force`. Ask the user first if they customized these files.
- `--no-config`: do not edit the Hermes `config.yaml`.

### `eling update` (alias `upgrade`)

```bash
eling update [--check] [--version <TAG>] [--force] [--json] [--repo <OWNER/REPO>]
```

### `eling serve`

Serve the local database over HTTP for remote clients.

```bash
ELING_SERVER_TOKEN=<16+ characters> eling serve [--bind 127.0.0.1:8787]
```

Clients set `ELING_SERVER_URL` and `ELING_SERVER_TOKEN`. Remote mode supports `ingest`, `remember`, `recall`, `grep`, `forget`, `timeline`, `status`, `sleep`, `rules-sync`, `hook`, and `space show`. `review`, `conflicts`, `trust`, `redact`, `migrate-db`, `space list`, and `mcp` need the server host.

### `eling rules-sync` & `eling migrate-db`

```bash
eling rules-sync
eling migrate-db <SOURCE_DB_PATH> [--rewrite-legacy-scope]
```

---

## Shell Quoting Tips

- **Windows PowerShell**: Use single quotes `'...'` when text includes `$` (e.g., `'$PLUGIN_ROOT'`, `'$0'`) or backticks so PowerShell passes the text literally. Escape a literal single quote inside single quotes by doubling it (`''`).
- **Bash / Zsh**: Use single quotes `'...'` for text containing `$`, `!`, or backticks.
- **Multiline or complex text**: Pipe into `--stdin` (or pass `-`) to bypass shell quoting completely:
  ```bash
  printf '%s' 'Use $BUN_HOME and "strict" mode' | eling remember --item-type standing_rule --stdin
  ```
- **Chaining commands**: Pass `--json` on `review list`, `conflicts`, `recall`, `remember`, or `status` whenever you need exact item IDs or metrics for a follow-up step.
