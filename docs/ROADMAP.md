# Roadmap

Pulso's primary product is a complete player inside the terminal. Checkboxes
track implementation separately from real-account validation; they are not dates.

## Next up

1. Restart Pulso and play another Spotify track using the saved Soloist session.
   Check pause, seek, skip, and volume with actual playback.
2. Verify continuous playback with a real album and a long playlist. Start the
   collection, add a song to the queue, then check that the collection resumes.
3. Check retry and error messages with Spotify unreachable and with the default
   audio output unavailable.
4. Measure CPU and cache growth during Spotify playback with the bars enabled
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
- [x] Catalog sign-in using PKCE, Soloist pairing, and optional librespot PKCE.
- [x] Launch and close Soloist from the TUI and reuse its saved session.
- [x] Separate render, catalog, and audio work; reject stale catalog responses.
- [x] Private token storage, token refresh, origin validation, and rate-limit handling.
- [x] Preserve shell utilities for scripting.
- [x] Verify catalog sign-in and real track search with the maintainer's account.
- [ ] Verify liked songs, playlist contents, and pagination.
- [x] Pair Soloist and verify audible playback from the TUI with the maintainer's Premium account.

Spotify refused the audio key (`0 1`) in the previous librespot playback test.
This matches [librespot's account compatibility issue](https://github.com/librespot-org/librespot/issues/1649)
and prevents verifying librespot with that account.

**Exit:** one terminal is enough for normal browsing and playback after initial
Spotify catalog and audio authorization.

## M1 — Reliability and polish

- [ ] Verify network loss, token revocation, audio session expiry, and reconnect behavior.
- [ ] Verify session restoration after clean quit and restart with real playback.
- [ ] Check every control against actual playback, including queued/context transitions.
- [x] Start an album or playlist from the TUI. Librespot also supports starting at the selected track.
- [x] Clickable playback controls and seeking from the progress bar.
- [x] Use the engine's queue to insert tracks ahead of the remaining collection.
- [x] Keep audio errors visible with retry or reauthorization instructions.
- [x] Display recognized Soloist pairing failures and restart Soloist from Settings.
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
- [ ] Improve first-use setup and document Spotify developer-mode account restrictions.
- [ ] Keyboard rebinding and more playback preferences.
- [ ] Add view-specific sorting and define how it interacts with pagination.
- [ ] Investigate editable queues and Spotify audio-level telemetry.
- [ ] Refine narrow-terminal layouts, accessibility, and focus visibility.
- [ ] Measure full-stack RSS, CPU, startup time, and cache growth.
- [ ] Verify delivered lossless stream quality when using Soloist.

## M2 — Local files

- [x] Browse folders and play mono or stereo FLAC with track tags.
- [x] Select a local file or a Spotify track from the same terminal interface.
- [x] Decode mono and stereo MP3 and Ogg Vorbis with track tags.
- [ ] Add multichannel FLAC.
- [ ] Index a searchable library across multiple folders.
- [ ] Add a local queue, gapless playback, and queue persistence.
- [ ] Prove the shared catalog/playback boundaries with a second implementation.

## M3 — Additional streaming sources

Investigate Tidal, Apple Music, and YouTube Music independently. Each requires a
sustainable full-track playback path on the target platform, documented account
requirements, and evidence for the available quality. A login or catalog-only
integration is not a supported player.

- [ ] Establish playback feasibility before adding a source to the UI.
- [ ] Normalize supported capabilities without hiding provider limitations.
- [ ] Verify search, personal library, playback, and maintenance requirements.

## M4 — Distribution

- [x] Isolate Linux audio dependencies and add Spotify preview builds for Apple Silicon macOS and Windows x64.
- [ ] Verify catalog sign-in, pairing, playback, and shutdown with real devices on macOS and Windows.
- [ ] Add local file output and native desktop media controls on macOS and Windows.
- [ ] Reproducible Linux release archives and checksums.
- [ ] Simple updates for the native player.
- [ ] Installation packages, shell completions, and manual page.
- [ ] Test other platforms before advertising support.

## Boundaries

No graphical/web UI, cloud playback service, required background daemon, shared
credentials, bundled Soloist binary, or unsupported quality claims. Initial
Spotify authorization starts in the terminal and completes on Spotify's website. Everyday use belongs inside Pulso's terminal screen.
