# LoadCompass Repository Guide

- Read [CHANGELOG.md](CHANGELOG.md), [Usage Guide](docs/en/guide.md), and [Architecture](docs/en/architecture.md) before making changes.
- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for testing, code style, and security conventions.
- Run `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` from the repository root before finishing. Keep all internal links pointing to files inside the repository.
- Use relative paths and synthetic fixtures only. Never commit host repository paths, personal branches, kubeconfigs, credentials, real service endpoints, or live run outputs.
- Documentation examples and specs never authorize connecting to live clusters, sending load, writing data, or publishing releases; require explicit authorization per run.

## Branching & Commits

- Develop on `main` using small, independently verifiable commits, or isolate major refactors on temporary branches.
- Tag official releases with semantic version tags (`vX.Y.Z`). Pushing, tagging, and publishing require explicit authorization.
