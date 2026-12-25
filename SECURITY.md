# Security Policy

## Supported Versions

Security fixes are applied to the latest minor release line:

| Version | Supported |
| ------- | --------- |
| `0.7.x` | Yes       |
| `< 0.7` | No        |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub Issues or Discussions.

Instead, use **GitHub Private Vulnerability Reporting**:

- Open a private security advisory at: [https://github.com/withabdul/eling/security/advisories/new](https://github.com/withabdul/eling/security/advisories/new)

Please include:

- A clear description of the vulnerability and its potential impact
- Affected `eling` version (`eling --version`) and OS
- Minimal steps to reproduce or proof of concept
- Any suggested fix or mitigation, if known

## Response Process

- **Acknowledgment:** We aim to acknowledge receipt within **72 hours**.
- **Triage & Fix:** Confirmed vulnerabilities will be prioritized for a patch release.
- **Disclosure:** We follow coordinated disclosure and will credit reporters in the advisory unless anonymity is requested.

## Scope

In scope:

- Local data safety and isolation in SQLite (`~/.eling/memory.db`) and space/project scoping
- Hard-scrub completeness in `eling forget` (ensuring scrubbed records do not linger in FTS5, vectors, links, or `AGENTS.md`)
- Installer script safety (`install.sh`, `install.ps1`) and release artifact integrity
- `eling serve` authentication, request handling, and scope validation, and the published Docker image
- Write-path secret redaction bypasses
- CLI, hook adapter, and HTTP client input handling (e.g., command injection, path traversal, or accidental secret leakage)

Out of scope:

- Vulnerabilities in third-party LLM providers, embedding servers, or agent harnesses outside `eling`'s codebase
- Access between spaces or author names by a holder of a valid `eling serve` token (documented trust model, see [docs/server.md](docs/server.md#4-security-model))
- Issues requiring pre-existing local root/administrator compromise of the user's machine
