# Architecture

## Product

Pulso is an interactive terminal music player. Running `pulso` opens a full-screen
interface with navigation, search, library views, a queue, and playback controls.
Shell subcommands are secondary automation utilities. The TUI manages the native audio
session and the temporary OAuth callback listener.

## Runtime

```mermaid
flowchart LR
    User[Keyboard / mouse] --> TUI[Ratatui terminal UI]
    TUI --> Catalog[Catalog worker]
    Catalog --> API[Spotify Web API · HTTPS / PKCE]
    Browser[Browser during sign-in] -->|Loopback callback| TUI
    TUI --> Player[Audio worker]
    Player --> Engine[librespot]
    Player --> FLAC[Symphonia FLAC decoder]
    Engine --> Audio[PulseAudio / PipeWire-Pulse]
    FLAC --> Audio
```

One Cargo package contains the UI, data models, workers, and provider code.
The terminal uses channels to communicate with a blocking catalog worker and
a Tokio runtime for the native audio engine.

The UI draws only when dirty or when playback progress advances. The event loop
polls the local callback socket without blocking during sign-in. Spotify HTTPS
requests run on the catalog worker with bounded timeouts. Catalog request IDs
prevent a late response from replacing a newer search or another library view.

## Modules

| Module | Responsibility |
| --- | --- |
| `tui/mod.rs` | Input modes, navigation, dialogs, request dispatch, and view state. |
| `tui/view.rs` | Full-screen layout, visual styling, and terminal rendering. |
| `catalog.rs` | Spotify catalog/library API, normalized media items, pagination, PKCE, refresh, and private storage. |
| `player.rs` | Native audio session, command dispatch, playback events, reconnect, and cleanup. |
| `local.rs` | FLAC folder browsing, metadata, decoding, and PulseAudio output. |
| `cli.rs`, `app.rs` | Startup selection and secondary shell utilities. |
| `config.rs` | Explicit options, environment, and XDG paths. |
| `provider.rs`, `providers/spotify.rs` | Existing provider-neutral shell actions and Spotify command translation. |
| `doctor.rs` | Read-only prerequisite and audio-session checks. |

Spotify and local FLAC share terminal navigation, playback controls, and status
feedback. Folder reads run on the catalog worker. The audio worker routes
commands to the selected source and stops the previous source when switching.
Local decoding and output run on a blocking task outside the terminal loop.

## Audio lifecycle

The native engine restores its reusable Spotify credentials when available.
The worker owns the session, player, mixer, and playback task. Selecting a track
loads it via the local player handle. Pulso closes the audio session when it exits.
Player events drive the now-playing display and progress. Commands are handled
asynchronously.

The browsed album or playlist URI travels with a track selection. The engine
loads the collection and receives the selected track as its starting point.
Pulso uses the engine's queue commands and events to keep manual additions and
collection playback in the same order. Cargo pins the librespot revision that
exposes these APIs.

Legacy Soloist shell commands run independently of the TUI and use the separately
installed executable. Pulso keeps their files separate from the native session.

## Catalog and account model

The catalog uses the user's Spotify developer app with OAuth PKCE. Audio uses
librespot's playback OAuth client. The audio callback is bound to
`127.0.0.1:5588/login` and the catalog callback to `127.0.0.1:8898/callback`.

`Ctrl+L` opens the account dialog. Before opening Spotify's authorization page,
Pulso generates a random PKCE verifier and state and binds a temporary listener
at `127.0.0.1:8898`. The browser redirects to `/callback` after authorization.
Pulso validates the callback origin, port, path, state, and authorization code
and exchanges the code over HTTPS. The listener closes once it receives the
matching callback, when the user cancels or exits, or after five minutes.

The Client ID is persisted separately from tokens. Token files use mode 0600 and
atomic replacement. Refresh tokens are retained when Spotify does not rotate
them. Tokens are never put in process arguments or printed. API requests and
pagination URLs must remain on the official HTTPS API origin; redirects are not
followed. Rate-limit responses prevent immediate retries until Retry-After passes.

Search uses Spotify's current limit of 10 items per page/type. Library pages use
up to 50. Playlist contents can be denied for playlists the account does not own
or collaborate on; show this as an API limitation, not an empty success.

## Terminal behavior

The UI has explicit input modes for normal navigation, search entry, account setup,
browser authorization, reference entry, and help. Typing `q` in
an input does not quit. Paste is bracketed and control characters are removed.
Unicode text is not split with byte indices.

Raw mode, alternate screen, cursor, bracketed paste, and mouse capture are
restored by an RAII guard on return or unwinding. Small terminal sizes render a
resize message instead of constructing invalid rectangles.

## Quality and verification

A capable engine is distinct from a selected preference, delivered stream, and
final output signal. No verified-lossless indicator is shown without telemetry
that proves the delivered stream. Do not infer input quality from PipeWire PCM
format. The native engine requests 320 kbps lossy streams.

Tests cover OAuth validation, private storage, API data parsing, stale responses,
input modes, rendering sizes, process ownership, local protocol behavior, and
secondary CLI compatibility. Real-account search/library and audible playback
remain manual integration checks until completed with evidence.

## References

- [Ratatui](https://ratatui.rs/)
- [librespot](https://github.com/librespot-org/librespot)
- [Spotify PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Search](https://developer.spotify.com/documentation/web-api/reference/search)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
