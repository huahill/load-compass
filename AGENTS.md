# LoadCompass Repository Guide

- Read [CHANGELOG.md](CHANGELOG.md), [Usage Guide](docs/en/guide.md), [Architecture](docs/en/architecture.md), and [Roadmap](docs/en/roadmap.md) before making changes.
- When implementing planned features, follow the milestone IDs, scope boundaries, and non-goals in [Roadmap](docs/en/roadmap.md), and update both `docs/en/roadmap.md` and `docs/zh-CN/roadmap.md` when a milestone item is completed.
- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for testing, code style, and security conventions.
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` from the repository root before finishing. Keep all internal links pointing to files inside the repository.
- Use relative paths and synthetic fixtures only. Never commit host repository paths, personal branches, kubeconfigs, credentials, real service endpoints, or live run outputs.
- Documentation examples and specs never authorize connecting to live clusters, sending load, writing data, or publishing releases; require explicit authorization per run.

## Branching & Commits

- Develop on `main` using small, independently verifiable commits, or isolate major refactors on temporary branches.
- Tag official releases with semantic version tags (`vX.Y.Z`). Pushing, tagging, and publishing require explicit authorization.

## Changelog

Record notable user-facing changes in English in [CHANGELOG.md](CHANGELOG.md)
under `Unreleased` in the same change. Use only populated sections in this order:
`Security`, `Removed`, `Changed`, `Deprecated`, `Fixed`, `Added`. Describe the effect
on users, mark incompatible entries with **Breaking:** and link substantial
migration steps. Omit internal work and routine dependency updates unless users
need to act. Run `cargo xtask changelog check` before submitting.

Follow [the release checklist](CONTRIBUTING.md#release-changelog) when preparing a stable tag.
