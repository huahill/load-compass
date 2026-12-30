# Contributing to LoadCompass

Thank you for contributing to LoadCompass! LoadCompass is a standalone Rust CLI with a built-in native async load engine (`tokio` + `hyper` + `quinn`/`h3` + `tokio-tungstenite` + pure-Rust `rustls`), zero external load-generator binaries (`k6`), zero C OpenSSL, and zero Python runtime dependencies.

## Development Workflow

1. Check `git status -sb` and read [docs/en/architecture.md](docs/en/architecture.md) and [docs/en/guide.md](docs/en/guide.md).
2. Keep changes focused, testable, and backward compatible with existing CLI contracts and JSON schemas.
3. Update both English and Chinese documentation (`README.md` / `README.zh-CN.md`, `docs/en/` / `docs/zh-CN/`), `CHANGELOG.md`, and `skills/load-compass/` whenever user-facing CLI behavior changes.
4. Keep all examples synthetic and sanitized. Never commit real cluster identifiers, kubeconfigs, credentials, internal URLs, or live reports.

## Verification

Run the full offline verification suite from the repository root with Rust 1.80+:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask changelog check
cargo build --release
out=$(mktemp -d)
./target/release/lc demo --out "$out/demo"
test -s "$out/demo/summary.json" && test -s "$out/demo/report.html"
git diff --check
```

## Documentation Structure

- `README.md` (English) & `README.zh-CN.md` (Chinese): entry-level overview and quickstart.
- `docs/en/` & `docs/zh-CN/`: complete user guide, architecture, L0–L3 stage boundaries, and explicit non-goals.
- `examples/`: runnable synthetic JSON specifications and datasets only.
- Keep temporary plans, scratch notes, and live run outputs outside the repository.

## Release changelog

Keep user-facing changes in [Unreleased](CHANGELOG.md#unreleased). Check the
file with `cargo xtask changelog check` and run `cargo test -p xtask`.

For stable releases, run `cargo xtask changelog prepare X.Y.Z` once
before committing the version change. Review `cargo xtask changelog notes vX.Y.Z`
and include the dated changelog in the release commit.
Use the same version as `Cargo.toml`. The tag workflow reads the tagged changelog
and publishes the notes with the standalone binaries and checksums. These local
steps do not authorize a push, tag or publication.
