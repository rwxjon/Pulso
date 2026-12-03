# Roadmap

Pulso's primary product is a complete player inside the terminal. Checkboxes
track implementation separately from real-account validation; they are not dates.

## Next up

1. Open an owned playlist and check that all its tracks load after the
   playlist-item parsing fix. Play a playlist owned by someone else with
   **m → Play from the start**.
2. Restart Pulso and play another Spotify track using the saved Soloist session.
   Check pause, seek, skip, and volume with actual playback.
3. Verify continuous playback with a real album and a long playlist. Start the
   collection, add a song to the queue, then check that the collection resumes.
4. Check retry and error messages with Spotify unreachable and with the default
   audio output unavailable.
5. Measure CPU and cache growth during Spotify playback with the bars enabled
   and disabled. On Linux x86_64 at 80×24, Pulso 0.4.2 reached the setup screen
   in a median of 3.4 ms across five starts and used 9.6 MiB RSS without Soloist.
   The signed-out stack with Soloist used 32.6 MiB PSS and 0.47% of one core
   over 15 seconds at idle.

## M0 — Interactive player foundation

- [x] Open the full-screen interface with `pulso`.
- [x] Dark theme, sidebar, library/results panel, persistent playback strip, and help.
- [x] Keyboard navigation, mouse scrolling/selection, resize handling, and safe exit.
- [x] Search tracks, albums, artists, and playlists through the official API.
- [x] Browse liked songs, playlists, collections, recent plays, and paginated results.
- [x] Live queue, play/pause, skip, seek, volume, shuffle, repeat, and enqueue controls.
- [x] Own the native audio session within the application's lifetime.
- [x] Catalog sign-in using PKCE and Soloist pairing.
- [x] Launch and close Soloist from the TUI and reuse its saved session.
- [x] Separate render, catalog, and audio work; reject stale catalog responses.
- [x] Private token storage, token refresh, origin validation, and rate-limit handling.
- [x] Preserve shell utilities for scripting.
- [x] Verify catalog sign-in and real track search with the maintainer's account.
- [ ] Verify liked songs, playlist contents, and pagination.
- [x] Pair Soloist and verify audible playback from the TUI with the maintainer's Premium account.

The embedded librespot engine was removed in December 2026. Its dependency
tree carried RustSec advisories without compatible fixes, and the maintainer's
account could not verify playback with it (audio key refused, `0 1`).

**Exit:** one terminal is enough for normal browsing and playback after initial
Spotify catalog and audio authorization.

## M1 — Reliability and polish

Real-account checks:

- [ ] Verify network loss, token revocation, audio session expiry, and reconnect behavior.
- [ ] Verify session restoration after clean quit and restart with real playback.
- [ ] Check every control against actual playback, including queued/context transitions.
- [ ] Verify delivered lossless stream quality when using Soloist.

Implemented:

- [x] Start an album or playlist from the TUI.
- [x] Clickable playback controls and seeking from the progress bar.
- [x] Use the engine's queue to insert tracks ahead of the remaining collection.
- [x] Keep audio errors visible with retry or reauthorization instructions.
- [x] Display recognized Soloist pairing failures and restart Soloist from Services.
- [x] Rework Now Playing with a full-width seek bar and optional playback bars.
- [x] Keep search controls in Search and give collection views more room.
- [x] Display measured audio levels for local files.
- [x] Remember playback bars, local volume, and the last browsed folder.
- [x] Default to Gruvbox Dark and remember the selected color theme.
- [x] Read current playlist items and display catalog errors inline.
- [x] Filter loaded lists and apply the same filter to later pages.
- [x] Add an item action menu for opening albums and artists, copying Spotify links, and enqueueing.
- [x] Expose Linux desktop media keys and now-playing metadata with MPRIS.
- [x] Display available Spotify covers in the player and in a larger terminal view.
- [x] Services view with each connected service, the Soloist build expiry, and the Pulso version.
- [x] Play albums and playlists by URI from the item actions, including playlists
      whose tracks Spotify does not list to apps (owned or collaborative only since February 2026).

Pending:

- [ ] Guided first run inside the app: Client ID, Soloist API key, and pairing as
      steps with clear status, instead of separate prompts.
- [ ] Document Spotify development-mode limits: Premium for the app owner and up to
      five allowlisted users per app.
- [ ] When a refresh fails with `invalid_grant` (revoked session), delete the stored
      token and ask the user to reconnect instead of showing a generic error.
- [ ] Fill the album column for album rows in search results.
- [ ] Keyboard rebinding and more playback preferences.
- [ ] Add view-specific sorting and define how it interacts with pagination.
- [ ] Investigate editable queues and Spotify audio-level telemetry.
- [ ] Refine narrow-terminal layouts, accessibility, and focus visibility.
- [ ] Measure full-stack RSS, CPU, startup time, and cache growth.

Security:

- [ ] Store sign-in tokens in the operating system's keychain (Secret Service,
      macOS Keychain, Windows Credential Manager) instead of a private JSON file.
- [ ] Enforce owner-only permissions on data folders that already exist, not only
      on the ones Pulso creates.

## M2 — Local files

- [x] Browse folders and play mono or stereo FLAC with track tags.
- [x] Select a local file or a Spotify track from the same terminal interface.
- [x] Decode mono and stereo MP3 and Ogg Vorbis with track tags.
- [ ] Add multichannel FLAC.
- [ ] Index a searchable library across multiple folders.
- [ ] Add a local queue, gapless playback, and queue persistence.

## M3 — Multi-service foundation

Pulso aims to be one terminal front end for several music services. Before a
second streaming service is added, the code must stop assuming Spotify.

- [ ] Replace the untyped JSON commands and events between the terminal, the audio
      worker, and Soloist with typed enums, so a wrong command fails to compile.
- [ ] Define provider-neutral catalog and playback interfaces. The terminal talks
      to them; Spotify becomes one implementation. Today the `MusicProvider` trait
      only serves the shell commands.
- [ ] Split `tui/mod.rs` (about 2,500 lines) into input handling, catalog events,
      player events, and the worker loop.
- [ ] Prove the shared catalog/playback boundaries with a second implementation
      (local files, then the first streaming service).

## M4 — Additional streaming sources

Each source requires a sustainable full-track playback path on the target
platforms, documented account requirements, terms that allow a third-party
player, and evidence for the available quality. A login or catalog-only
integration is not a supported player. Sources are studied in this order.

### SoundCloud (first)

Feasibility study, answered with documentation and a minimal prototype before
any UI work:

- [ ] API access: can a new app register today, which OAuth flow it uses (PKCE),
      and the rate limits.
- [ ] Terms: whether a third-party player may stream full tracks, and attribution
      or branding rules.
- [ ] Playback: stream formats and protocols (progressive, HLS, codecs), and whether
      Pulso can decode and output them itself on Linux, macOS, and Windows.
- [ ] Account content: likes, playlists, reposts, and follows through the API;
      what SoundCloud Go+ changes (for example previews instead of full tracks).
- [ ] Decision written in this roadmap, with sources: go, go with limits, or no-go.
- [ ] If go: catalog and playback provider behind the M3 interfaces, a Services
      entry, and documentation.

### Later candidates

- [ ] YouTube Music: same study. Official API coverage and terms for playback are
      the main open questions.
- [ ] Tidal: same study, including quality tiers.
- [ ] Apple Music: same study.

Common work for every source:

- [ ] Normalize supported capabilities without hiding provider limitations.
- [ ] Verify search, personal library, playback, and maintenance requirements.

## M5 — Distribution

- [x] Isolate Linux audio dependencies and add Spotify preview builds for Apple Silicon macOS and Windows x64.
- [x] Install scripts for Linux, macOS, and Windows that check requirements and ask before installing them.
- [x] Simple updates: `--update` in the install scripts, a daily new-version notice,
      and a Soloist expiry warning.
- [ ] Verify catalog sign-in, pairing, playback, and shutdown with real devices on macOS and Windows.
- [ ] Add local file output (for example `cpal`) and native desktop media controls
      (for example `souvlaki`) on macOS and Windows.
- [ ] Reproducible Linux release archives and checksums.
- [ ] Installation packages, shell completions, and manual page.
- [ ] Test other platforms before advertising support.

## Boundaries

No graphical/web UI, cloud playback service, required background daemon, shared
credentials, bundled Soloist binary, or unsupported quality claims. Initial
Spotify authorization starts in the terminal and completes on Spotify's website. Everyday use belongs inside Pulso's terminal screen.
