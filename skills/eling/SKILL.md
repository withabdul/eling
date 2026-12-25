---
name: eling
description: >-
  Manage persistent cross-session memory via the `eling` CLI: save standing rules,
  preferences, and facts; capture verbatim notes; search past decisions, error logs,
  and timelines; resolve memory conflicts; manage team spaces; and permanently forget
  stored memories. Use this skill whenever the user asks to remember or save a rule,
  preference, or fact ("remember that...", "always...", "ingat bahwa...", "simpan ke
  memori"), asks what was decided or happened in earlier sessions ("what did we decide
  about...", "kemarin kita pakai apa?", "check memory"), wants to search exact past
  errors or symbols across sessions, asks to forget or erase something from memory
  ("forget...", "lupakan...", "hapus memori..."), or wants to review, curate,
  consolidate, or configure `eling` spaces and conflicts — even if they do not mention
  `eling` or the CLI explicitly.
---

# Eling Memory CLI

Use the `eling` CLI to read, write, curate, and scrub long-term memory in the centralized local SQLite engine (`~/.eling/memory.db`).

Lifecycle hooks (`eling hook`) already handle automatic capture and per-turn recall in the background. Invoke `eling` directly when the user explicitly asks to store, search, inspect, review, consolidate, or erase memory, or when you need deeper evidence than what the pre-invocation hook injected.

Use the CLI rather than `eling mcp` (the MCP server is deprecated in favor of CLI + hooks + this skill).

## Command Selection

| User intent | Command | Why this one |
|---|---|---|
| Save an explicit rule, preference, or confirmed fact | `eling remember` | Writes active `user_confirmed` L1 immediately, runs CRT conflict checks, and syncs `AGENTS.md`. |
| Record raw notes, transcripts, or verbatim logs | `eling ingest` | Zero-LLM append to L0 ledger (`unverified` by default); consolidated later by `eling sleep`. |
| Recall past decisions, architecture, or context | `eling recall` | 3-path hybrid search (FTS5 BM25 + dense vectors + entity graph + SQE + recent turns). |
| Find an exact error code, file path, or symbol | `eling grep` | Exact literal / `*` glob match over raw L0 text without tokenization loss. |
| Inspect chronological history in a date window | `eling timeline` | Lists verbatim L0 events ordered by timestamp (`--since` / `--until`). |
| Permanently erase a topic or secret | `eling forget` | Transactionally scrubs L0, L1 (with lineage repair), FTS5, vectors, graph links, and `AGENTS.md`. |
| Curate unverified or contested items | `eling review` | Inspect, approve, edit, reject/purge, or resolve conflicts. |
| Inspect open conflicts or author trust | `eling conflicts` / `eling trust` | Lists `CONTESTED` claims and per-author domain trust scores. |
| Consolidate logs or backfill vectors | `eling sleep` | Runs a lease-guarded one-shot sleep cycle (`--reembed` after embedding model changes). |
| Configure workspace / team namespaces | `eling space` | Shows active scope resolution or initializes `.eling.json`. |
| Check store health, counts, and active providers | `eling status` | Reports DB size, event/item/vector counts, `AGENTS.md` status, and active providers in one call. |
| Find or mask credentials already stored in memory | `eling redact` | Dry-run by default; `--apply` masks secrets in place and keeps the rest of the record. |
| Turn semantic embeddings on or off | `eling embed` | Installs, inspects, or removes the embedding provider in `~/.eling/config.json`. |
| Wire hooks into a coding agent | `eling integrations` | Lists, installs, or uninstalls templates for Hermes, Antigravity, Codex, Cursor, and OpenCode. |
| Update the CLI binary | `eling update` | Installs a release in place and verifies SHA-256 when the release has checksums (`--check` only reports). |
| Share one database between machines | `eling serve` | Runs the optional HTTP server; clients set `ELING_SERVER_URL` and `ELING_SERVER_TOKEN`. |

## Daily Examples

Global flags (`--db`, `--rules-md`, `--scope`, `--space`, `--author`) work before or after any subcommand:

```bash
eling remember --item-type standing_rule "Always use bun runtime instead of npm"
eling remember --item-type semantic_fact --json "Research notes live in D:/withabdul/research"
eling ingest --verified "Decided to keep storage local-only in SQLite for v0.5"
eling recall --space acme --all-projects "payment gateway"
eling recall --as-of 2026-06-01T00:00:00Z "deployment target"
eling grep --all-projects "ECONNREFUSED"
eling status --json
eling forget "old staging api key"
```

Use `--all-projects` on `recall`, `grep`, `timeline`, `conflicts`, `review list`, or `status` to search across all projects in the active space(s) (`space:<space>/proj:*`), or pass repeatable `--read-scope <URI|SPACE>` to merge specific scopes.

For multiline text or strings with quotes/`$`, pipe into `eling remember --stdin` (or `-`) and `eling ingest --stdin` (or `-`) to avoid shell quoting issues.

Write concise, standalone statements for `eling remember` (e.g., `"Always use bun runtime"` rather than conversational filler) because `standing_rule` and `preference` items render directly into `AGENTS.md`.

Before running `eling forget` on a very broad or single-word query (like `"config"` or `"test"`), preview matches with `eling grep` or confirm with the user so unrelated history is not wiped.

Eling masks detected credentials (`[REDACTED:<kind>]`) before it stores text. Do not store secrets on purpose, and use `--no-redact` only when the user asks for it. `eling redact --apply` and `eling forget` change stored data, so show the dry-run or matches first.

`eling recall` shortens long dialogues to all user turns plus the most relevant assistant turns. Add `--full` when you need the complete text.

## Shared Server Mode

When `ELING_SERVER_URL` is set, the CLI and hooks use a shared `eling serve` instance and the local `memory.db` is not used. `eling status` then shows `server_url`. The commands `review`, `conflicts`, `trust`, `redact`, `migrate-db`, and `space list` return an error in this mode: tell the user to run them on the server host with `ELING_SERVER_URL` unset. Other people can read what you store there, so write to the correct space.

## Evidence Discipline

1. **Prefer newer and verified claims**: Favor the latest ISO-8601 timestamp and `user_confirmed` / `tool_verified` items over older or `unverified` notes.
2. **Surface conflicts instead of guessing**: If results include `CONTESTED` claims, show both viewpoints with their `author_id` and timestamps and offer `eling review resolve <winner_id>`.
3. **Abstain when memory is silent**: If `eling recall` and `eling grep` find no supporting evidence, state clearly that the fact is not in memory instead of guessing.
4. **Avoid shell quoting issues**: On Windows PowerShell, wrap text containing `$` in single quotes `'...'`, or pipe complex/multiline input via `--stdin` (or `-`).

## References (Load Only When Needed)

- **[references/cli-reference.md](references/cli-reference.md)** — Read when you need exact flags, JSON output fields, `redact` / `embed` / `integrations` / `update` / `serve` / `migrate-db` / `rules-sync`, or shell quoting details.
- **[references/spaces-and-governance.md](references/spaces-and-governance.md)** — Read when working with team spaces (`.eling.json`, Write-Single / Read-Merge), `CONTESTED` conflict resolution (`eling review`), verification gates, `eling trust`, `eling sleep` options, or environment variables.
