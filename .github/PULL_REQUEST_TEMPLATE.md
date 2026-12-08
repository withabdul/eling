## Summary

Describe what this pull request changes and why.

## Related Issue

Closes #

## Type of Change

- [ ] Bug fix
- [ ] New feature
- [ ] Refactor / performance improvement
- [ ] Documentation / benchmarks
- [ ] Installer / CI / tooling

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test --all-targets`
- [ ] `cargo check --features local-onnx --all-targets` (if touching embedding backends or features)
- [ ] Installer syntax/lint checks (`shellcheck install.sh` / PowerShell parser, if touching installer scripts)

## Checklist

- [ ] Added or updated tests covering the change
- [ ] Updated relevant docs (`README.md`, `docs/`, or `GLOSSARY.md`) if behavior or flags changed
- [ ] Confirmed no user data files (`memory.db`, `config.json`, `AGENTS.md`) are overwritten unexpectedly
- [ ] Confirmed retrieval/sleep changes are general-purpose (no benchmark-specific hacks)
