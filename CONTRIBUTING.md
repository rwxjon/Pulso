# Contributing

Start with the [architecture](docs/ARCHITECTURE.md) and [roadmap](docs/ROADMAP.md).
Keep changes focused on a working terminal behavior and document any external
account or engine requirements.

## Local checks

Use Rust stable with the rustfmt and clippy components:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Commit `Cargo.lock`: Pulso is an application. Do not commit compiled artifacts,
service keys, sessions, caches, downloaded playback engines, or personal logs.

## Code and provider changes

- Keep CLI parsing, application decisions, and provider details separate.
- Pass process arguments directly; never build a shell command from user input.
- Validate capabilities before advertising them. Catalog access is not playback.
- Keep provider credentials and identifiers out of the generic playback model.
- Add tests for meaningful behavior, provider boundaries, and failure paths.
- Use a fake engine for automated Spotify tests. Real-account tests are manual.
- Do not describe selected quality as verified stream quality without evidence.
- Keep Soloist downloads and updates outside Pulso's distribution artifacts.

For a playback change, describe how it was tested and clearly distinguish mocked
integration checks from actual audible playback. Include reproducible steps for
account-dependent failures without sharing credentials or personal library data.

## Releasing a version

Pulso's update notice compares the running version with the repository's
release tags, so every release needs a tag:

1. Bump `version` in `Cargo.toml` and run `cargo build` to refresh `Cargo.lock`.
2. Commit the change on `main`.
3. Tag it with the same version and push the tag: `git tag v0.8.0 && git push origin v0.8.0`.

Only `vMAJOR.MINOR.PATCH` tags count; other tags are ignored.
