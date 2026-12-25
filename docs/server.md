# Shared Server & Docker

Eling is local-first. By default, every CLI command and hook opens `~/.eling/memory.db` directly and no server is necessary. `eling serve` is an **optional** mode that shares one database between machines or teammates over HTTP.

```mermaid
flowchart LR
    A["Machine A\neling CLI + hooks"] -- "HTTP + bearer token" --> S["eling serve"]
    B["Machine B\neling CLI + hooks"] -- "HTTP + bearer token" --> S
    S --> DB["memory.db\n(SQLite WAL)"]
    S -. optional .-> E["Ollama / llama-server\nembeddings"]
```

---

## 1. Start a Server

The token must have at least 16 characters. Keep it in the environment, because command-line arguments are visible in the process list.

```bash
export ELING_SERVER_TOKEN="$(openssl rand -hex 32)"
eling serve
```

| Flag | Environment Variable | Default | Description |
|---|---|---|---|
| `--bind <HOST:PORT>` | `ELING_SERVER_BIND` | `127.0.0.1:8787` | Listen address |
| `--token <TOKEN>` | `ELING_SERVER_TOKEN` | *(required)* | Bearer token that clients must send |
| `--db <PATH>` | `ELING_DB_PATH` | `~/.eling/memory.db` | Database that the server owns |

The server reads its embedding, sleep LLM, Decisions API, and redaction settings from its own environment and `~/.eling/config.json`. Client settings for these features have no effect on the server.

---

## 2. Connect a Client

Set two variables on each client machine. Use the environment that starts your coding agent, so that the hooks can read them:

```bash
export ELING_SERVER_URL="https://eling.example.com"
export ELING_SERVER_TOKEN="<same token as the server>"
eling status
```

- Remote mode is active when `ELING_SERVER_URL` is set. It has priority over `--db` and `ELING_DB_PATH`.
- `ELING_SERVER_URL` and `ELING_SERVER_TOKEN` are environment variables only. `config.json` and `.eling.json` do not accept them.
- The client still resolves `space`, `project`, `author`, and Read-Merge scopes from flags, `.eling.json`, and `~/.eling/config.json`.
- Existing data does not move. To move it, make a consistent backup with `sqlite3 ~/.eling/memory.db ".backup eling-backup.db"`. Do not copy only `memory.db` while Eling is in use, because recent data can still be in the WAL file. Copy the backup to the server host and run `eling migrate-db <file>` there with `ELING_SERVER_URL` unset.

### Command Support

| Commands | Behavior in remote mode |
|---|---|
| `ingest`, `remember`, `recall`, `grep`, `forget`, `timeline`, `status`, `sleep`, `rules-sync`, `hook`, `space show` | Use the server |
| `space init`, `embed`, `integrations`, `update` | Operate on the local machine only |
| `review`, `conflicts`, `trust`, `redact`, `migrate-db`, `space list`, `mcp` | Return an error. Run them on the server host with `ELING_SERVER_URL` unset |
| `--no-redact` | Return an error. The server controls redaction |

Request timeouts are 120 seconds for commands, 600 seconds for `sleep`, and 4 seconds for each hook request.

### Hooks in Remote Mode

- Hook templates do not change. `eling hook` sends the payload to `/v1/hook`.
- On `stop`, the client reads the local transcript and uploads only new turns, in batches of approximately 4 MiB of text (one larger turn goes alone). When a large upload takes too long, the next `stop` continues it. It keeps the read position in `~/.eling/remote-state.db`.
- On `session-start` and `pre-invocation`, the client writes the standing rules that the server returns to the local `AGENTS.md`.
- If the server is not available, hooks fail open: the agent continues, and Eling writes a warning to `stderr`. The Hermes adapter returns the error to the plugin.
- The server runs sleep consolidation in a background thread. Clients do not start sleep workers.

---

## 3. Docker

The [`Dockerfile`](../Dockerfile) builds a non-root image that stores all data in `/data`. [`docker-compose.yml`](../docker-compose.yml) publishes the port on `127.0.0.1` only.

```bash
export ELING_SERVER_TOKEN="$(openssl rand -hex 32)"
docker compose up -d --build
curl http://127.0.0.1:8787/health
```

Release tags publish `linux/amd64` and `linux/arm64` images to `ghcr.io/withabdul/eling`, starting with `v0.7.0`.

### Optional Embedding Sidecars

```bash
# Ollama
ELING_EMBED_PROVIDER=ollama ELING_EMBED_URL=http://ollama:11434 \
  docker compose --profile ollama up -d --build

# llama-server
ELING_EMBED_PROVIDER=openai-compatible ELING_EMBED_URL=http://llama-server:8080/v1 \
  docker compose --profile llama-server up -d --build
```

| Variable | Default | Description |
|---|---|---|
| `ELING_SERVER_TOKEN` | *(required)* | Bearer token |
| `ELING_PUBLISH` | `127.0.0.1:8787` | Host address and port to publish |
| `ELING_EMBED_PROVIDER` / `ELING_EMBED_URL` / `ELING_EMBED_MODEL` / `ELING_EMBED_TIMEOUT_MS` | `none` / *(empty)* / `embeddinggemma-2` / `1000` | Embedding settings for the server |
| `ELING_LLAMA_MODEL` | `unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL` | GGUF model for the `llama-server` profile |

### Administration

The container uses `eling` as its entry point, so you can run commands that need direct database access:

```bash
docker compose exec eling eling review list --all-projects --space acme
docker compose exec eling eling redact --dry-run --all-scopes
```

Use a local Docker volume for `/data`. SQLite WAL does not work correctly on network file systems. Run one server for each database.

---

## 4. Security Model

- **One shared token.** Each person who has the token can read, write, and forget memory in **every** space, including `personal`. Give the token only to people who trust each other. To separate groups, run separate servers.
- **Use unique personal spaces.** On a shared server, all clients that use the default `personal` space share it. Set `default_space` in `~/.eling/config.json` to a unique name, for example `abdul`. A `space` in `.eling.json` has priority over it. Eling adds `personal` to the read scopes of a non-personal space by default, so also set `read_spaces` in `.eling.json`. Check the result with `eling space show`.
- **Authors are not authenticated.** The client declares `author`. Use it as provenance, not as proof of identity.
- **No TLS.** `eling serve` speaks plain HTTP, and the client sends the token without encryption to an `http://` URL. For access from other machines, use a TLS reverse proxy, a VPN, or an SSH tunnel.
- **Redaction runs on the server**, before storage. Secrets still travel from the client to the server.
- **Connection limits.** The server accepts 64 connections at a time, and slow requests time out. This is not full protection against denial of service, so do not expose the port to the internet without a reverse proxy.
- `/health` is the only endpoint without authentication. It returns the status and the version.

---

## 5. HTTP API

All `/v1/*` endpoints need `Authorization: Bearer <token>`. Requests and responses are JSON. Requests need a `Content-Length` header (chunked bodies are not accepted). The maximum request body is 32 MiB, and `limit` values are capped at 1,000.

### Common Scope Fields

| Field | Default | Description |
|---|---|---|
| `scope_uri` | *(derived)* | Explicit Scope URI. Has priority over `space` and `project` |
| `space` / `project` | `personal` / `default` | Build `space:<space>/proj:<project>` |
| `read_scopes` | write scope only | Scope URIs that read endpoints merge |
| `author` | `me` | Provenance author |

Endpoints that write reject a scope with a wildcard.

### Endpoints

| Method and Path | Request Fields | Response |
|---|---|---|
| `GET /health` | – | `{ "status": "ok", "version": "..." }` |
| `POST /v1/ingest` | **`text`**, `role`, `session`, `occurred_at`, `verified` | `MemoryEvent` |
| `POST /v1/remember` | **`content`**, `item_type` (`standing_rule`), `session` | `RememberOutcome` |
| `POST /v1/recall` | **`query`**, `author_filter`, `as_of`, `limit` (`10`), `recent` (`0`), `render` (`false`) | `RecallResult`, plus `context` (prompt text) when `render` is `true` |
| `POST /v1/grep` | **`pattern`**, `case_sensitive`, `limit` (`20`) | `MemoryEvent[]` |
| `POST /v1/forget` | **`query`** | `ForgetReport` |
| `POST /v1/timeline` | `author_filter`, `since`, `until`, `limit` (`25`) | `MemoryEvent[]` |
| `GET` or `POST /v1/status` | – | Version, database size, providers, and counts |
| `POST /v1/sleep` | `batch_limit` (`100`), `reembed`, `semantic_dedup`, `llm_fold` | `SleepReport` (`acquired_lease: false` when a cycle already runs) |
| `POST /v1/rules` | – | `{ "markdown": "..." }` |
| `POST /v1/hook` | **`harness`**, **`event`**, `payload`, `transcript` | `{ "output": {...}, "rules_markdown": "..." }`. Internal endpoint for `eling hook` |

Fields in **bold** are required.

```bash
curl -sS http://127.0.0.1:8787/v1/recall \
  -H "Authorization: Bearer $ELING_SERVER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"space":"acme","project":"billing","query":"primary database","render":true}'
```

### Errors

Errors have the form `{ "error": "message" }`.

| Status | Cause |
|---|---|
| `400` | Invalid JSON, field, or scope |
| `401` | Missing or incorrect token |
| `404` / `405` | Unknown endpoint or incorrect method |
| `408` / `411` / `431` | Request too slow, no `Content-Length`, or headers too large |
| `413` | Request body larger than 32 MiB |
| `500` | Internal error. Details are in the server `stderr` |

---

## Next Steps

- Team namespaces, trust, and conflicts: **[Spaces, Provenance & Governance](spaces-and-governance.md)**
- All environment variables: **[Configuration & Troubleshooting](configuration.md)**
