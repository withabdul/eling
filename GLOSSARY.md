# Eling Domain Glossary

- **Event**: An immutable, verbatim UTF-8 record of a single turn or verified tool outcome captured at write time without LLM processing. Assigned a monotonic sequence number, ISO-8601 timestamp, content hash, scope, and verification status.
- **Memory Item**: A curated knowledge entry derived from one or more Events (`standing_rule`, `preference`, `episodic_note`, `semantic_fact`, or `procedural_skill`) carrying explicit temporal validity, lifecycle status, and lineage.
- **Standing Rule**: A high-priority, active behavioral instruction or user preference rendered in a bounded static block at the top of prompt context for high compliance and prefix-cache reuse.
- **Scope URI**: A hierarchical namespace identifying ownership and visibility (`space:personal/proj:<name>` for personal memory, `space:<team>/proj:<name>` for team spaces; legacy `user:me/proj:<name>` remains supported). Enforced as a mandatory pre-filter before retrieval scoring.
- **Space**: A top-level memory namespace separating personal (`personal`) and team/shared contexts inside the centralized local store (`~/.eling/memory.db`), configured globally via `~/.eling/config.json` or per repository via `.eling.json`.
- **Author & Actor Role**: Explicit separation of provenance identity (`author_id`, e.g. `abdul`, `budi`, `assistant`) from turn role (`actor_role`: `user`, `assistant`, `tool`, `tool_error`, `system`).
- **Write-Single / Read-Merge**: Access pattern where every write targets one active scope while recall can pre-filter and merge multiple read scopes (for example, team space + personal space).
- **Verification Status**: Provenance strength of an Event (`unverified`, `tool_verified`, `user_confirmed`). Procedural skills may only be promoted from externally verified events.
- **Supersedes Chain**: An explicit directed link from a newer Memory Item to an older one it replaces, marking the older item `superseded` while preserving audit history.
- **Contested Item**: A Memory Item whose conflict with another active claim cannot be deterministically resolved; both claims remain surfaced with provenance rather than silently overwritten.
- **Lineage**: The list of `source_event_ids` backing a Memory Item. When a source Event is forgotten or invalidated, dependent items are automatically repaired or invalidated.
- **Fast-Path Directive**: An explicit user command to remember/enforce a rule or forget/delete information, applied immediately without waiting for sleep consolidation.
- **Delta Injection**: Per-conversation tracking of previously injected memory IDs so lifecycle hooks only inject newly relevant memories and avoid prompt trajectory bloat.
- **Sleep Consolidation**: An off-path, one-shot worker operating under a lease lock that processes unconsolidated Events, anchors relative dates to ISO-8601, extracts and folds Memory Items, repairs stale lineage, backfills embeddings, regenerates Standing Rules, and exits immediately.
- **Unlearning (Forget)**: Complete scrubbing of matching Events, dependent Memory Items, full-text index entries, vector embeddings, and graph links so forgotten information cannot resurface in recall.
