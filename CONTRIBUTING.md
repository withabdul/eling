# Contributing to eling

Thanks for your interest in contributing to **eling**!

By participating in this project, you agree to follow our [Code of Conduct](CODE_OF_CONDUCT.md).

## Where to Start

- **Questions, ideas, or benchmark discussions:** Open a thread in [GitHub Discussions](https://github.com/withabdul/eling/discussions).
- **Bug reports and feature requests:** Use the structured [Issue templates](https://github.com/withabdul/eling/issues/new/choose).
- **Security vulnerabilities:** Follow [SECURITY.md](SECURITY.md) instead of opening a public issue.
- **Architecture & terminology:** Read [docs/architecture.md](docs/architecture.md), [docs/development.md](docs/development.md), and [GLOSSARY.md](GLOSSARY.md) before making larger design changes.

## Design Principles

Please keep contributions aligned with `eling`'s core guarantees:

1. **Local-first & zero-LLM write path:** The local mode must work without a server. Verbatim writes (`L0`) must remain fast, deterministic, and independent of external LLM APIs.
2. **Generalizable retrieval only:** Retrieval and sleep changes must solve general memory problems. Do not add dataset-specific rules, hardcoded benchmark patterns, or overfitting hacks.
3. **Preserve user data:** Installers, upgrades, uninstalls, and migrations must never overwrite or delete `~/.eling/memory.db`, `~/.eling/config.json`, or customized `AGENTS.md` files unless explicitly requested (e.g., `eling forget`).
4. **Canonical domain naming:** Follow the terminology defined in [GLOSSARY.md](GLOSSARY.md).

## Development Setup

### Prerequisites

- **Rust `1.85+`** (edition 2021)
- **`rustfmt`** and **`clippy`** components

### Build & Test

Run the same checks enforced by [`.github/workflows/ci.yml`](.github/workflows/ci.yml) before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

If your changes touch embedding backends or optional features, also verify:

```bash
cargo check --features local-onnx --all-targets
```

If your changes touch `install.sh` or `install.ps1`:

```bash
sh -n install.sh
shellcheck install.sh
```

On Windows PowerShell:

```powershell
$tokens = $null; $errors = $null
[System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path "install.ps1"), [ref]$tokens, [ref]$errors) | Out-Null
$errors
```

If your changes touch `Dockerfile`, `docker-compose.yml`, or `src/server/`, and Docker is available:

```bash
docker build -t eling:dev .
ELING_SERVER_TOKEN=local-check-token-0123 docker compose config --quiet
```

## Pull Request Workflow

1. Fork the repository and create a focused branch from `main`.
2. Keep pull requests scoped to one logical change.
3. Add or update unit/integration tests (`src/**/tests.rs`, `tests/core_tests/`, or `tests/eval_harness/`) for behavior changes.
4. Update relevant documentation under `docs/` or `README.md` when changing CLI flags, config options, or integrations.
5. Use [Conventional Commits](https://www.conventionalcommits.org/) for commit messages (e.g., `feat(retrieval): ...`, `fix(cli): ...`, `docs(readme): ...`, `chore(ci): ...`).
6. Fill out the pull request template completely and link any related issue.

## License

By contributing to `eling`, you agree that your contributions will be licensed under the [Apache License, Version 2.0](LICENSE).
