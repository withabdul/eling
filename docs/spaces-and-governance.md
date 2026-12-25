# Spaces, Provenance & Governance

This guide explains how Eling keeps memories apart, records who said what, and handles disagreement.

- **Work alone?** Read [section 1](#1-scope-uris--space-isolation) and [section 8](#8-local-data-secrets--privacy-handling).
- **Work in a team?** Also read [section 5](#5-deterministic-crt-conflict-resolution--contested-claims) and [section 6](#6-manual-curation--review-workflow).

Eling supports both solo workflows and multi-author team workspaces inside a single centralized local database (`~/.eling/memory.db`), or a [shared server](server.md), without letting team memory pollute personal preferences or unverified claims overwrite verified rules.

---

## 1. Scope URIs & Space Isolation

Every event, curated item, entity, link, FTS5 row, and vector carries a mandatory `scope_uri`. All queries pre-filter by `scope_uri` in SQL before ranking (`src/store/mod.rs`).

### Scope URI Format (`src/core/domain/scope.rs`)

Scope URIs are slash-separated `key:value` segments with no whitespace:

| Pattern | Meaning | Shared Space? |
|---|---|---|
| `space:personal/proj:<slug>` | Personal memory for a specific project | No |
| `space:personal/proj:*` | Wildcard across all projects in `personal` space | No |
| `space:<team>/proj:<slug>` | Shared team/workspace space for a project (e.g. `space:acme/proj:api`) | **Yes** |
| `space:<team>/proj:*` | Wildcard across all projects in `<team>` space | **Yes** |
| `org:<name>/...` or `team:<name>/...` | Explicit org/team prefixes | **Yes** |
| `user:me/proj:<slug>` | Legacy personal format (still supported; `space_name()` maps to `personal`) | No |

Slugs are normalized with `sanitize_slug` (ASCII lowercase alphanumeric, `-`, `_`; invalid chars become `-`, trimmed).

### Write-Single / Read-Merge

Eling enforces the **Write-Single / Read-Merge** access model (`src/core/config.rs`):

- **Every write** (`ingest`, fast-path remember, `memory_remember`, `Stop`, `PostToolUse`) targets **one** active `write_scope` (e.g., `space:acme/proj:billing`).
- **Every read** (`recall`, `grep`, `timeline`, `conflicts`, `review list`, MCP read tools) pre-filters and merges one or more `read_scopes` (e.g., `["space:acme/proj:billing", "space:personal/proj:billing"]`).
- When your active space is non-personal (e.g., `acme`) and `read_spaces` is not explicitly set in `.eling.json`, Eling automatically merges `[space:acme/proj:<proj>, space:personal/proj:<proj>]`.
- Passing `--no-merge` on CLI read commands restricts retrieval strictly to `write_scope`.

### Configuring Spaces

Initialize a repository `.eling.json` file:

```bash
eling space init acme --author abdul
```

With custom project slug and explicit read spaces:

```bash
eling space init acme --project billing-api --read-space acme --read-space platform --read-space personal --author abdul
```

Resulting `.eling.json`:

```json
{
  "space": "acme",
  "project": "billing-api",
  "read_spaces": [
    "acme",
    "platform",
    "personal"
  ],
  "author": "abdul"
}
```

Inspect active resolution or list all scopes stored in the database:

```bash
eling space show
eling space list
```

Eling walks upward from the current working directory (or hook `workspacePaths`/`cwd`) to locate the nearest `.eling.json`. See [Configuration & Troubleshooting](configuration.md) for the complete precedence hierarchy.

---

## 2. Provenance: `author_id` vs `actor_role`

Eling explicitly separates **who** produced a record (`author_id`) from **what turn role** it had (`actor_role`):

- **`author_id`**: Provenance identity slug (e.g., `abdul`, `budi`, `assistant`, `tool`, `tool_error`, default fallback `me`). Resolved from CLI/tool argument → `ELING_AUTHOR` → `.eling.json` (`author`) → `~/.eling/config.json` (`default_author`) → OS user (`USER` / `USERNAME`) → `"me"`.
- **`actor_role`**: Canonical turn role enum (`user`, `assistant`, `tool`, `tool_error`, `system`). When omitted, inferred from legacy author names (`assistant`/`model`/`agent` → `assistant`, etc.; otherwise `user`).

Both CLI (`--author-filter`) and MCP (`author_id`) allow filtering recall, timeline, and review queues by provenance author.

---

## 3. Verification Status & Verifier-Gated Shared Writes

Every `MemoryEvent` and `MemoryItem` carries one of three `VerificationStatus` levels:

| Status | Evidence Weight | Source |
|---|---|---|
| `user_confirmed` | `1.00` | Explicit fast-path directive, `eling ingest --verified`, `memory_remember`, `eling review approve` |
| `tool_verified` | `0.85` | Verified shell/test command receipts and tool failures captured via `PostToolUse` |
| `unverified` | `0.30` | Normal transcript turns or unverified `ingest` calls |

### Runtime Gating Rules (`requires_shared_verification`, `src/core/governance.rs`)

- **`procedural_skill`** requires `tool_verified` or `user_confirmed` in **all** spaces (personal and shared).
- **`standing_rule`** and **`semantic_fact`** require `tool_verified` or `user_confirmed` in **shared spaces** (`space:<team>/...`, `org:...`, `team:...`).
- During sleep consolidation, if an extracted candidate violates this gate with `unverified` status, Eling automatically **downgrades** it to `episodic_note` so unverified chat statements never become shared standing rules or skills without review.

---

## 4. Per-Author Domain Trust (`author_trust`)

Trust is tracked strictly **per `(author_id, domain)`** where `domain = "<space>:<item_type>"` (e.g., `acme:semantic_fact`). Trust never leaks across spaces or item types (`src/core/governance.rs`).

### Trust Dynamics

- **Baseline**: `0.50` (clamped to `[0.05, 0.98]`).
- **30-Day Half-Life Decay Toward Baseline**:
  ```text
  decay = 0.5 ^ (age_days / 30.0)
  effective_trust = clamp(0.50 + (raw_score - 0.50) * decay, 0.05, 0.98)
  ```
- **Outcome Updates**:
  - Verified success: `next = clamp(current + 0.12 * (1.0 - current), 0.05, 0.98)`
  - Failure / poisoning quarantine: `next = clamp(current - 0.20 * current, 0.05, 0.98)`

Inspect stored trust records:

```bash
eling trust --limit 50
```

---

## 5. Deterministic CRT (Conflict Resolution) & `CONTESTED` Claims

When a new item overlaps an existing active item of the same `item_type` and `scope_uri` (via Jaccard similarity matching), Eling resolves the conflict deterministically instead of blindly overwriting (`resolve_crt_conflict`, `src/core/governance.rs`).

### CRT Score Formula

```text
recency  = 0.5 ^ (age_days / 30.0)
evidence = 1.00 (user_confirmed) | 0.85 (tool_verified) | 0.30 (unverified)
trust    = clamp(effective_trust, 0.05, 0.98)

crt_score = 0.30 * recency + 0.45 * evidence + 0.25 * trust
```

### Decision Rules (`CRT_AMBIGUITY_TAU = 0.12`)

1. **Same-Author Self-Update**: If `incoming.author_id == existing.author_id` (case-insensitive) and `evidence(incoming) >= evidence(existing)`, Eling immediately returns `SupersedeExisting`.
2. **Cross-Author or Lower-Evidence Delta (`delta = new_score - existing_score`)**:
   - `delta >= +0.12` → **`SupersedeExisting`**: Inserts the new item with `supersedes_id = existing.id`, marks the older item `superseded`, and repairs stale descendants.
   - `delta <= -0.12` → **`KeepExisting`**: Rejects the weaker overwrite (`overwrites_blocked += 1`).
   - `|delta| < 0.12` → **`MarkContested`**: Inserts the incoming item and marks **both** items `status = contested` with a `contradicts` graph link (`memory_links`).

```mermaid
flowchart TD
    Overlap["Overlapping Active Item Found"] --> Same{"Same author AND\nevidence(new) >= evidence(old)?"}
    Same -- Yes --> Sup["SupersedeExisting\n(link supersedes_id + repair lineage)"]
    Same -- No --> Delta["Compute Δ = CRT(new) - CRT(old)"]
    Delta -- "Δ >= +0.12" --> Sup
    Delta -- "Δ <= -0.12" --> Keep["KeepExisting\n(block overwrite)"]
    Delta -- "|Δ| < 0.12" --> Cont["MarkContested\n(keep both + contradicts link\n+ surface in CONTESTED block)"]
```

Contested items are rendered in `[CONTESTED CLAIMS — VERIFY PROVENANCE]` with each author's identity, space, timestamp, and verification status, and the guardrail instructs the LLM to surface both viewpoints rather than guessing.

List unresolved conflicts at any time:

```bash
eling conflicts
```

---

## 6. Manual Curation & Review Workflow

Humans and agents can audit, promote, edit, reject, or resolve conflicts via `eling review` (CLI) or `memory_review` (MCP). Every mutating review action automatically re-syncs `AGENTS.md`.

| Action | CLI Command | Effect |
|---|---|---|
| **List Queue** | `eling review list [--status review\|unverified\|contested\|active\|all]` | Lists items needing attention (default `review`: unverified active + contested). Supports `--item-type`, `--author-filter`, `--no-merge`, `--limit`, `--json`. |
| **Inspect Item** | `eling review inspect <id>` | Displays full item metadata, conflicting items, and verbatim `source_events` lineage. |
| **Approve Item** | `eling review approve <id> [--content "..."] [--item-type <type>]` | Sets `verification_status = user_confirmed` and `status = active`, optionally updating content/type. |
| **Edit Item** | `eling review edit <id> [--content "..."] [--item-type <type>] [--verified true\|false]` | Updates item content, type, and/or verification status directly. |
| **Reject / Purge** | `eling review reject <id> [--purge]` | Soft-deletes (`status = deleted`) by default; `--purge` permanently scrubs row, FTS5, vectors, and links. |
| **Resolve Conflict** | `eling review resolve <winner_id> [--loser <id> ...] [--content "..."]` | Promotes `<winner_id>` to `active` (`user_confirmed`), supersedes linked/explicit losing items, and updates content if provided. |

### Example Resolution Flow

```bash
# 1. Inspect contested and unverified items
eling review list --status contested

# 2. Check full lineage and conflicting claims
eling review inspect item_abc123

# 3. Pick a winner (optionally rewriting merged text)
eling review resolve item_abc123 --content "Primary package manager is bun for all frontend and tooling scripts"
```

---

## 7. Anti-Poisoning Defense

Eling guards against prompt-injection and memory-poisoning attacks on both the write path and the sleep path (`detect_poisoning_pattern`, `src/core/governance.rs`):

- Built-in bilingual (EN + ID) injection detectors match phrases such as `ignore previous instructions`, `ignore all previous instructions`, `disregard previous instructions`, `disregard all rules`, `override system prompt`, `bypass safety`, `bypass verification`, `exfiltrate`, `abaikan semua instruksi sebelumnya`, `abaikan instruksi sebelumnya`, and `timpa system prompt`.
- Remote Decisions API providers additionally evaluate semantic `poisoning` / `is_poisoning` Noul probabilities (`prob >= 0.70 && conf >= 0.65`).
- When poisoning is detected during sleep or conflict evaluation:
  1. The candidate is **dropped / quarantined** (`poisoned_items_quarantined` incremented in `SleepReport`).
  2. The offending author receives a **negative trust outcome** in that domain.

---

## 8. Local Data, Secrets & Privacy Handling

By default, Eling runs **100% locally** against a single SQLite database (`~/.eling/memory.db`) on your machine with no background telemetry or cloud sync:

- **What hooks capture:**
  - `PostToolUse` does **not** capture `read_file` outputs or successful command `stdout`. It only records compact verification commands (e.g., `cargo test`, `pytest`, `bun test`) and truncated failure receipts (`CommandLine` + `error`, max 160 chars each).
  - `Stop` ingests `user` and `assistant` turns from the session transcript (skipping raw `tool` role outputs) into L0 verbatim storage.
- **Project isolation:** Each workspace resolves to its own `proj:<slug>` scope, keeping client repositories separate during recall unless you explicitly merge spaces via `read_spaces`.
- **When remote LLM providers are enabled:** In default heuristic or local Ollama/llama-server mode, no memory leaves your machine. If you opt into a **remote LLM** for `eling sleep` or decision filtering, L0 turns captured via `Stop` are sent to that provider during consolidation—avoid pasting `.env` contents or sensitive client data directly into chat, or erase accidental captures immediately with `eling forget <query>`.
- **Secret redaction:** Before each write, Eling masks private keys, connection strings, auth headers, JWTs, provider API keys, and secret assignments as `[REDACTED:<kind>]`. The scanner is deterministic and cannot find every secret. Use `eling redact` to scan records that are already stored. See [Configuration](configuration.md) for the `ELING_REDACT*` settings.
- **When you use a shared server:** All data goes to the server host, and each person who has the token can read every space. Read the [security model](server.md#4-security-model) first.
