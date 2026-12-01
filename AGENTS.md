# Pulso development instructions

Read `docs/ARCHITECTURE.md` and `docs/ROADMAP.md` before changing the product boundary.

- Pulso is a full-screen interactive terminal music player. Running `pulso` opens the TUI.
- Search, library navigation, queue, and playback controls belong inside that screen. Shell commands are secondary utilities.
- Pulso owns the lifetime of the native audio session. Never require a second terminal or a background service for normal use.
- Target Linux first. Do not claim support for another platform without checking it.
- The default Spotify engine and Soloist shell commands use a separately installed executable. Never vendor or redistribute it.
- Keep Spotify protocol and API details inside the catalog/player/provider modules, outside terminal drawing code.
- Build on one Cargo package until a concrete need justifies a workspace split.
- Keep the UI event loop separate from blocking network/audio work. Use the official catalog API for real search and library data.
- Do not add a cloud backend, web UI, or persistent application server. Bind temporary catalog and audio PKCE callback listeners to IPv4 loopback only and close it when the sign-in attempt ends.
- Never record service credentials or pass them in process arguments. Keep setup local.
- Bind the unauthenticated Soloist control endpoint to loopback only.
- Distinguish engine capabilities, configured preferences, delivered stream quality, and output quality.
- Advertise only implemented providers. Do not add placeholder account flows.
- Keep public documentation in English and update roadmap checkboxes from evidence.
- Commit `Cargo.lock` and run formatting, clippy with warnings denied, and the CLI tests.
- Automated tests must not use a real music account or play audio.
- Preserve existing user changes. Do not push directly to `main` without an explicit request.
