# Spaces, Governance, Curation & Configuration

Reference for team namespaces, verification gates, conflict resolution, sleep consolidation, and configuration.

## 1. Spaces & Write-Single / Read-Merge

Every record in `~/.eling/memory.db` carries a mandatory `scope_uri`, pre-filtered in SQL before ranking:

| Scope URI Pattern | Meaning | Shared? |
|---|---|---|
| `space:personal/proj:<slug>` | Personal memory for one project | No |
| `space:personal/proj:*` | Personal wildcard across all projects | No |
| `space:<team>/proj:<slug>` | Team memory for one project | Yes |
| `space:<team>/proj:*` | Team wildcard across all projects | Yes |
| `user:me/proj:<slug>` | Legacy personal scope (maps to `personal`) | No |

### Access Model

- **Write-Single**: Every write (`remember`, `ingest`, hooks) targets one active `write_scope`.
- **Read-Merge**: Read commands (`recall`, `grep`, `timeline`, `conflicts`, `review list`) merge `read_scopes` automatically. In a non-personal space (e.g., `acme`), Eling defaults to reading `[space:acme/proj:<proj>, space:personal/proj:<proj>]` unless overridden in `.eling.json` or bypassed with `--no-merge`.

### Workspace Setup (`.eling.json`)

```bash
eling space init acme --project billing-api --read-space acme --read-space platform --read-space personal --author abdul
eling space show
eling space list
```

Eling walks upward from the current working directory to locate the nearest `.eling.json`.

---

## 2. Verification Status & Shared-Space Gates

| Status | Evidence Weight | Typical Source |
|---|---|---|
| `user_confirmed` | `1.00` | `eling remember`, `eling ingest --verified`, fast-path directives, `eling review approve` |
| `tool_verified` | `0.85` | Verified shell test/lint receipts and tool errors via `PostToolUse` |
| `unverified` | `0.30` | Normal chat turns or unverified `eling ingest` |

### Verifier-Gated Writes

- `procedural_skill` requires `tool_verified` or `user_confirmed` in **all** spaces.
- `standing_rule` and `semantic_fact` require `tool_verified` or `user_confirmed` in **shared spaces** (`space:<team>/...`, `org:...`, `team:...`).
- Unverified candidates consolidated during `eling sleep` that violate this gate are automatically downgraded to `episodic_note` until explicitly approved via `eling review approve`.

---

## 3. Conflicts (CRT) & Manual Curation Workflow

When overlapping claims arise across authors or time, Eling scores them deterministically using recency decay, evidence strength, and per-author domain trust (`author_trust`, scoped strictly per `(author_id, "<space>:<item_type>")`).

- Clear winner (`|Δscore| >= 0.12`): newer or stronger claim supersedes the older item cleanly (`supersedes_id`) or keeps the stronger existing item (`kept_existing: true`).
- Ambiguous tie (`|Δscore| < 0.12`): both items are kept and marked `CONTESTED` instead of silently overwriting.

### Resolving Contested or Unverified Items

1. List items needing attention:
   ```bash
   eling review list --status contested --json
   eling review list --status unverified --json
   ```
2. Inspect full provenance and conflicting items:
   ```bash
   eling review inspect <ITEM_ID> --json
   ```
3. Settle the item (present both sides to the user before resolving a `CONTESTED` pair):
   ```bash
   eling review resolve <WINNER_ID> --loser <LOSER_ID>
   eling review resolve <WINNER_ID> --content "Merged consensus statement"
   eling review approve <ITEM_ID> --item-type standing_rule
   eling review edit <ITEM_ID> --content "Clarified text" --verified true
   eling review reject <ITEM_ID>          # soft-delete (status=deleted)
   eling review reject <ITEM_ID> --purge  # permanent scrub
   ```

`approve`, `edit`, `reject`, and `resolve` automatically re-sync `AGENTS.md`.

---

## 4. Sleep Consolidation & Key Environment Variables

Hooks automatically spawn detached one-shot `eling sleep` workers on `SessionStart` (when unconsolidated tokens > 0) and `Stop` (when unconsolidated tokens >= watermark). Run `eling sleep` manually when the user wants immediate consolidation, deduplication, or vector backfill (`--reembed`).

| Variable | Default | Purpose |
|---|---|---|
| `ELING_DB_PATH` | `~/.eling/memory.db` | Centralized SQLite database path |
| `ELING_RULES_PATH` | `$PLUGIN_ROOT/rules/AGENTS.md` → `~/.eling/AGENTS.md` | Auto-generated standing rules file |
| `ELING_SPACE` / `ELING_AUTHOR` / `ELING_SCOPE_URI` | `.eling.json` / `~/.eling/config.json` | Namespace & provenance overrides |
| `ELING_EMBED_PROVIDER` | `embed.provider` in `~/.eling/config.json`, then `none` | `ollama`, `openai-compatible`, `onnx`, or `none` (configure anytime with `eling embed install <ollama\|llama-server\|openai-compatible>`) |
| `ELING_EMBED_MODEL` / `ELING_EMBED_DIMS` | `embeddinggemma-2` / full | Embedding model and optional Matryoshka dims |
| `ELING_SLEEP_SEMANTIC_DEDUP` | `false` | Enable semantic deduplication during sleep |
| `ELING_SLEEP_LLM_FOLD` | `false` | Enable LLM-assisted episodic note folding |
| `ELING_SLEEP_WATERMARK_TOKENS` | `15000` | Token threshold to trigger sleep on `Stop` |
| `ELING_CONTEXT_FOCUS` | `true` | Focused context for long dialogues (`0` / `off` / `full` disables) |
| `ELING_CONTEXT_MAX_ASSISTANT_TURNS` / `ELING_CONTEXT_MAX_CHARS` | `8` / `0` (no limit) | Focused context budgets |
| `ELING_REDACT` | `true` | Secret masking on write (the server setting applies in remote mode) |
| `ELING_SERVER_URL` / `ELING_SERVER_TOKEN` | *(unset)* | Use a shared `eling serve` instance instead of the local database |

On a shared server, all holders of the token can read and write every space, and `author` is not authenticated.
