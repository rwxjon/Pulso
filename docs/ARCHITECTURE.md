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
    Desktop[Linux desktop media controls] <-->|MPRIS / D-Bus| Media[MPRIS worker]
    Media <-->|Playback state / commands| TUI
    TUI --> Catalog[Catalog worker]
    Catalog --> API[Spotify Web API · HTTPS / PKCE]
    TUI --> Cover[On-demand artwork worker]
    Cover --> CDN[Spotify image CDN]
    Browser[Browser during sign-in] -->|Loopback callback| TUI
    TUI --> Player[Audio worker]
    Player -->|Loopback WebSocket| Soloist[Managed Soloist process]
    Player --> Engine[Optional librespot]
    Player --> Local[Symphonia local decoder]
    Engine --> LinuxAudio[PulseAudio / PipeWire-Pulse]
    Soloist --> SystemAudio[Native audio output]
    Local --> LinuxAudio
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
| `tui/theme.rs` | Gruvbox and Classic color palettes. |
| `tui/preferences.rs` | Playback preferences and serialized background writes. |
| `tui/cover.rs` | Bounded Spotify cover downloads, terminal graphics, and text rendering. |
| `tui/media.rs` | Linux MPRIS metadata and desktop commands over the session bus. |
| `catalog.rs` | Spotify catalog/library API, normalized media items, pagination, PKCE, refresh, and private storage. |
| `player.rs` | Platform audio routing, playback events, and cleanup. |
| `player/librespot.rs` | Optional Linux librespot session, transport, and playback state. |
| `player/soloist.rs` | Soloist child lifecycle, loopback WebSocket, device activation, and playback commands. |
| `local.rs` | Folder browsing, FLAC/MP3/Vorbis metadata and decoding, and PulseAudio output. |
| `cli.rs`, `app.rs` | Startup selection and secondary shell utilities. |
| `config.rs` | Explicit options, native state and cache paths, and private writes. |
| `provider.rs`, `providers/spotify.rs` | Existing provider-neutral shell actions and Spotify command translation. |
| `doctor.rs` | Read-only prerequisite and audio-session checks. |

Spotify and local files share terminal navigation, playback controls, and status
feedback. Folder reads run on the catalog worker. The audio worker routes
commands to the selected source and stops the previous source when switching.
Local decoding and output run on a blocking task outside the terminal loop.

## Audio lifecycle

The default Spotify engine is the separately installed Soloist executable.
The worker owns its child process and uses its loopback WebSocket. Soloist
restores its saved Spotify session on launch. Pulso closes the child when it
exits or switches to local audio. Player events drive the now-playing display
and progress. Commands are handled asynchronously.
The Services view can restart the managed child. Pulso reads its console output through a
local socket and converts recognized pairing failures into fixed messages.
An anonymous pipe carries console output to the classifier, which discards the raw
text and retains only a recognized pairing failure. On Windows the worker gives
the managed child its own console process group for shutdown. The worker always
waits for its child and can terminate it if graceful shutdown fails.

Soloist accepts a single URI for each play request. Pressing Enter plays the
selected track. Ctrl+Enter sends the collection URI and starts at the beginning.
Both Spotify engines use their own queue commands and events.

The optional embedded librespot engine is compiled only on Linux with the
`librespot` Cargo feature; `build.rs` sets `cfg(librespot_engine)` for that case,
and other Linux builds use an uninhabited stand-in (`player/librespot_stub.rs`).
It owns its Spotify session, player, mixer,
and playback task. It receives the browsed album or playlist URI together with
the selected track and starts the collection at that track. Cargo pins the
librespot revision exposing these APIs. Its session files are separate from
Soloist's data.

## Catalog and account model

The catalog uses the user's Spotify developer app with OAuth PKCE. Soloist
pairs through the Spotify app's device picker and stores its own session.
Librespot uses a separate playback OAuth client. Its callback is bound to
`127.0.0.1:5588/login` and the catalog callback to `127.0.0.1:8898/callback`.

`Ctrl+L` opens the account dialog. Before opening Spotify's authorization page,
Pulso generates a random PKCE verifier and state and binds a temporary listener
at `127.0.0.1:8898`. The browser redirects to `/callback` after authorization.
Pulso validates the callback origin, port, path, state, and authorization code
and exchanges the code over HTTPS. The listener closes once it receives the
matching callback, when the user cancels or exits, or after five minutes.

The Client ID is persisted separately from tokens. Token files use atomic
replacement and mode 0600 on Unix. On Windows, the default directory is the
user's Local AppData and files inherit its access rules. Refresh tokens are retained when Spotify does not rotate
them. Tokens are never put in process arguments or printed. API requests and
pagination URLs must remain on the official HTTPS API origin; redirects are not
followed. Rate-limit responses prevent immediate retries until Retry-After passes.

Search uses Spotify's current limit of 10 items per page/type. Library pages use
up to 50. Playlist contents can be denied for playlists the account does not own
or collaborate on; show this as an API limitation, not an empty success.
Playlist entries use Spotify's current `item` field, with the older `track`
field accepted when present. Only an object counts as that wrapper: track
objects themselves carry `"track": true` and `"episode": false`. Albums and
playlists can be played by URI from the item actions without listing them. The terminal shows a failed page with its error and
a retry shortcut. Successful empty results have their own message.

## Terminal behavior

The UI has explicit input modes for normal navigation, search entry, list filtering,
account setup, browser authorization, reference entry, and help. Typing `q` in
an input does not quit. Paste is bracketed and control characters are removed.
Unicode text is not split with byte indices.

List filtering matches title, artist, and album in the items already loaded.
The filtered rows refer back to the original items, so selection and queue order
use the source list.

The now-playing panel keeps the seek bar and transport on separate rows.
Optional playback bars appear beside the track information. The local audio
worker reports peaks from its decoded output samples at most ten times per
second when enabled. Spotify uses an animation driven by the playback position.
The animation stops when playback pauses. Pressing `v` hides the bars and
disables peak calculation for local files. When Spotify supplies a cover URL, a
lazy worker fetches and decodes the image with a 640-pixel long-edge limit.
Recognized terminals use Kitty graphics, Sixel, or the iTerm2 inline protocol.
Generic terminals and terminal multiplexers use smoothed quadrant blocks in
256-color or truecolor mode.

The MPRIS worker is present only while Pulso runs in a Linux session with D-Bus.
It publishes now-playing metadata and passes desktop commands to the same
transport as the terminal controls.

The color theme, playback bars, local volume, and the last browsed folder are saved in
`preferences.json` under the profile data directory. A background writer
merges changed fields under a lock before replacing the file atomically.
The `--music-dir` option selects the initial folder for that launch.

Raw mode, alternate screen, cursor, bracketed paste, and mouse capture are
restored by an RAII guard on return or unwinding. Small terminal sizes render a
resize message instead of constructing invalid rectangles.

## Quality and verification

A capable engine is distinct from a selected preference, delivered stream, and
final output signal. No verified-lossless indicator is shown without telemetry
that proves the delivered stream. Do not infer input quality from PipeWire PCM
format. Soloist supports lossless playback when Spotify provides it. Librespot
requests 320 kbps lossy streams.

Tests cover OAuth validation, private storage, API data parsing, stale responses,
input modes, rendering sizes, process ownership, local protocol behavior, and
secondary CLI compatibility. Real-account search/library and audible playback
remain manual integration checks until completed with evidence.

## References

- [Ratatui](https://ratatui.rs/)
- [librespot](https://github.com/librespot-org/librespot)
- [Soloist WebSocket API](https://developer.spotify.com/documentation/soloist/reference/websocket-api)
- [Spotify PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Search](https://developer.spotify.com/documentation/web-api/reference/search)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
