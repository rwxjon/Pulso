# Roadmap

Pulso's primary product is a complete player inside the terminal. Checkboxes
track implementation separately from real-account validation; they are not dates.

## M0 — Interactive player foundation

- [x] Open the full-screen interface with `pulso`.
- [x] Dark theme, sidebar, library/results panel, persistent playback strip, and help.
- [x] Keyboard navigation, mouse scrolling/selection, resize handling, and safe exit.
- [x] Search tracks, albums, artists, and playlists through the official API.
- [x] Browse liked songs, playlists, collections, recent plays, and paginated results.
- [x] Live queue, play/pause, skip, seek, volume, shuffle, repeat, and enqueue controls.
- [x] Start/stop the local audio helper within the application's lifetime.
- [x] Hidden Soloist key entry and in-app catalog sign-in using PKCE.
- [x] Separate render, catalog, and audio work; reject stale catalog responses.
- [x] Private token storage, token refresh, origin validation, and rate-limit handling.
- [x] Preserve shell utilities for scripting.
- [ ] Complete catalog sign-in with the maintainer's account.
- [ ] Verify real search, liked songs, playlist contents, and pagination.
- [ ] Pair the audio engine and verify audible playback entirely from the TUI.

**Exit:** one terminal is enough for normal browsing and playback after initial
Spotify account authorization and first-time engine pairing.

## M1 — Reliability and polish

- [ ] Verify network loss, token revocation, expired engine builds, and reconnect behavior.
- [ ] Verify session restoration after clean quit and restart with real playback.
- [ ] Check every control against actual playback, including queued/context transitions.
- [ ] Improve first-use setup and document Spotify developer-mode account restrictions.
- [ ] Keyboard rebinding and persistent preferences.
- [ ] Better catalog artwork display when terminal capabilities permit it.
- [ ] Refine narrow-terminal layouts, accessibility, and focus visibility.
- [ ] Measure full-stack RSS, CPU, startup time, and cache growth.
- [ ] Verify lossless source telemetry if the official engine makes it available.

## M2 — Local files

- [ ] Native local-file audio engine with FLAC and common lossy formats.
- [ ] Directory/library scanning, metadata, gapless playback, and queue persistence.
- [ ] Prove the shared catalog/playback boundaries with a second implementation.
- [ ] Select the source from inside the same terminal interface.

## M3 — Additional streaming sources

Investigate Tidal, Apple Music, and YouTube Music independently. Each requires a
sustainable full-track playback path on the target platform, documented account
requirements, and evidence for the available quality. A login or catalog-only
integration is not a supported player.

- [ ] Establish playback feasibility before adding a source to the UI.
- [ ] Normalize supported capabilities without hiding provider limitations.
- [ ] Verify search, personal library, playback, and maintenance requirements.

## M4 — Distribution

- [ ] Reproducible Linux release archives and checksums.
- [ ] Simple updates with Soloist kept outside Pulso's artifacts.
- [ ] Installation packages, shell completions, and manual page.
- [ ] Test other platforms before advertising support.

## Boundaries

No graphical/web UI, cloud playback service, required background daemon, shared
credentials, bundled Soloist binary, or unsupported quality claims. Initial
Spotify authorization still uses Spotify's website; initial audio pairing uses
its Connect device picker. Everyday use belongs inside Pulso's terminal screen.
