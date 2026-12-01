# Architecture

## Product

Pulso is an interactive terminal music player. Running `pulso` opens a full-screen
interface with navigation, search, library views, a queue, and playback controls.
Shell subcommands are secondary automation utilities. There is no web frontend,
cloud backend, application HTTP server, or required user-managed daemon.

## Runtime

```mermaid
flowchart LR
    User[Keyboard / mouse] --> TUI[Ratatui terminal UI]
    TUI --> Catalog[Catalog worker]
    Catalog --> API[Spotify Web API · HTTPS / PKCE]
    TUI --> Player[Audio worker]
    Player --> IPC[Local engine control connection]
    IPC --> Engine[Spotify Soloist child process]
    Engine --> Audio[PipeWire / PulseAudio]
```

One Cargo package contains the UI, data models, workers, and provider code. No
async runtime is required. Standard channels pass requests and responses between
the UI and two background worker threads.

The UI draws only when dirty or when playback progress advances. Network calls
have bounded timeouts and never run in the event/render loop. Catalog request IDs
prevent a late response from replacing a newer search or another library view.

## Modules

| Module | Responsibility |
| --- | --- |
| `tui/mod.rs` | Input modes, navigation, dialogs, request dispatch, and view state. |
| `tui/view.rs` | Full-screen layout, visual styling, and terminal rendering. |
| `catalog.rs` | Spotify catalog/library API, normalized media items, pagination, PKCE, refresh, and private storage. |
| `player.rs` | Audio helper ownership, local control events, command dispatch, reconnect, and cleanup. |
| `cli.rs`, `app.rs` | Startup selection and secondary shell utilities. |
| `config.rs` | Explicit options, environment, and XDG paths. |
| `provider.rs`, `providers/spotify.rs` | Existing provider-neutral shell actions and Spotify command translation. |
| `doctor.rs` | Read-only prerequisite and audio-session checks. |

The interactive player currently targets Spotify directly. A second audio
provider should extract the proven catalog/player boundaries into shared
interfaces; do not advertise a generic provider implementation before it exists.

## Audio lifecycle

On startup the audio worker first tries to attach to an existing local Soloist
endpoint. If none is reachable, it starts the official executable using the
already saved credentials and a 256 MiB cache. Logs go to a private cache file,
not over the terminal screen. Errors appear in the player's status area.

Soloist exposes a local WebSocket for IPC, bound to loopback with an OS-assigned
port. This is the official engine's control surface, not a hosted application
server. Pulso never exposes a public listener. The UI does not start an HTTP
listener, install a service, or ask the user to keep a second terminal running.

The worker retains the actual `Child` handle for an engine it starts. On exit it
closes that engine gracefully, with a bounded termination fallback. It never
terminates an external engine it attached to. A stale PID file does not grant
permission to kill any process.

The engine's events provide auth state, playback metadata, queue changes, and
position updates. Commands are accepted asynchronously; acceptance is not proof
of audible playback. The UI interpolates progress locally between events.

## Catalog and account model

The Soloist API key authorizes audio; it does not authorize search/library APIs.
The catalog uses a separate public Spotify application Client ID and user OAuth
PKCE. No Client Secret is needed or accepted.

`Ctrl+L` opens the account dialog. The worker generates a random verifier/state,
opens Spotify's authorization page, and waits for the user to paste the full
redirect URL into the terminal. Pulso verifies the exact callback origin, port,
path, state, and unique authorization code before exchanging it over HTTPS.
There is no callback HTTP server. The browser connection-error page after the
local redirect is expected in this flow.

The Client ID is persisted separately from tokens. Token files use mode 0600 and
atomic replacement. Refresh tokens are retained when Spotify does not rotate
them. Tokens are never put in process arguments or printed. API requests and
pagination URLs must remain on the official HTTPS API origin; redirects are not
followed. Rate-limit responses prevent immediate retries until Retry-After passes.

Search uses Spotify's current limit of 10 items per page/type. Library pages use
up to 50. Playlist contents can be denied for playlists the account does not own
or collaborate on; show this as an API limitation, not an empty success.

## Terminal behavior

The UI has explicit input modes: normal navigation, search entry, account setup,
callback entry, hidden audio-key entry, reference entry, and help. Typing `q` in
an input does not quit. Paste is bracketed and control characters are removed.
Unicode text is not split with byte indices.

Raw mode, alternate screen, cursor, bracketed paste, and mouse capture are
restored by an RAII guard on return or unwinding. Small terminal sizes render a
resize message instead of constructing invalid rectangles.

## Quality and verification

A capable engine is distinct from a selected preference, delivered stream, and
final output signal. No verified-lossless indicator is shown without telemetry
that proves the delivered stream. Do not infer input quality from PipeWire PCM
format. Resource measurements must include both Pulso and Soloist.

Tests cover OAuth validation, private storage, API data parsing, stale responses,
input modes, rendering sizes, process ownership, local protocol behavior, and
secondary CLI compatibility. Real-account search/library and audible playback
remain manual integration checks until completed with evidence.

## References

- [Ratatui](https://ratatui.rs/)
- [Soloist WebSocket API](https://developer.spotify.com/documentation/soloist/reference/websocket-api)
- [Spotify PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Search](https://developer.spotify.com/documentation/web-api/reference/search)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
