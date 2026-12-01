# Pulso

🎵 Your music. Your terminal.

Pulso is a full-screen music player written in Rust. Open `pulso` and stay in one
terminal: search, browse your library, manage the queue, and control playback.
Spotify is the first provider; other audio sources are planned.

**Early development:** the terminal UI and official API integrations are implemented.
Real-account search, library access, and audible playback still need end-to-end
verification. Pulso does not claim that a selected quality setting proves lossless.

## Open the player

```sh
cargo install --path . --locked
pulso
```

Linux is the initial target. Spotify playback requires a separately installed
[Spotify Soloist 1.4+](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates),
a Premium account, and a working PipeWire or PulseAudio session.

Pulso starts and stops its local audio helper automatically. There is no web UI,
hosted backend, autostart service, or second terminal to maintain.

## Inside Pulso

- **Search:** tracks, albums, artists, and playlists; open collections and play results.
- **Liked songs, playlists, recently played:** your real Spotify library, with pagination.
- **Queue:** upcoming tracks, with a shortcut to add a selected song.
- **Now playing:** title, artist, album, elapsed time, progress, volume, shuffle, and repeat.
- **Settings:** connect your catalog account, save your audio key, and retry the engine.
- **Keyboard and mouse:** arrows or Vim-style movement, scrolling, selection, and shortcuts.

Network requests and audio events are processed outside the drawing loop. Pulso
redraws on changes and updates progress at two frames per second while playing.

## Spotify setup

Spotify requires two separate authorizations:

1. **Audio:** your Soloist API key. Enter it in **Settings → Shift+K**. On the first
   run, select **Pulso** in Spotify's device picker once to pair the audio engine.
2. **Search and library:** your Spotify Web API application's public Client ID.
   Press **Ctrl+L** inside Pulso to connect it. No Client Secret is used.

Register this exact redirect URI in your Spotify application:

```text
http://127.0.0.1:8898/callback
```

Pulso uses PKCE and does not start an HTTP callback server. After browser approval,
the local redirect may show a connection error. Copy the full address-bar URL,
paste it into Pulso's sign-in dialog, and press Enter. This is a one-time account
setup; subsequent sessions refresh their tokens automatically.

The Soloist key already saved by `pulso spotify setup` remains usable. See the
[full Spotify guide](docs/SPOTIFY.md) for requirements and troubleshooting.

## Controls

| Key | Action |
| --- | --- |
| `/` | Focus search; Enter submits, Esc cancels |
| `1`–`6` | Search, liked songs, playlists, queue, recent, settings |
| `Tab` | Switch sidebar / results |
| `↑` / `↓`, `j` / `k` | Move selection |
| `Enter` | Open collection / play track |
| `Ctrl+Enter` | Play selected collection where the terminal supports it |
| `Backspace` | Previous collection |
| `PageDown` | Move down / load the next page |
| `[` / `]` | Previous / next search category |
| `Space` | Play / pause |
| `n` / `p` | Next / previous track |
| `←` / `→` | Seek backward / forward 10 seconds |
| `−` / `+` | Volume down / up |
| `s` / `r` | Shuffle / cycle repeat mode |
| `a` | Add selected track to queue |
| `Ctrl+L` | Connect or reconnect catalog account |
| `Ctrl+O` | Open a Spotify link or URI |
| `Ctrl+R` | Reload the current catalog view |
| `?` | Help |
| `q` / `Ctrl+C` | Quit; stop the audio helper Pulso started |

An already running Soloist instance can be attached to; Pulso does not stop an
externally owned engine when quitting. Normal use does not require starting one.

## Quality

Soloist supports Spotify lossless up to 24-bit/44.1 kHz with Premium. Enable it
for the **Pulso Connect device** in Spotify's device-specific quality settings.
The current delivered stream and the complete output path remain **unverified**
until measured. Pulso does not re-encode the music or show a false lossless badge.

## Configuration and development

State defaults to `$XDG_DATA_HOME/pulso/spotify` or `~/.local/share/pulso/spotify`.
The audio cache defaults to `$XDG_CACHE_HOME/pulso/spotify` or
`~/.cache/pulso/spotify`, bounded to 256 MiB. Set `PULSO_SOLOIST_BIN`,
`PULSO_DATA_DIR`, `PULSO_CACHE_DIR`, or `PULSO_SPOTIFY_CLIENT_ID` to override defaults.
`.env` files are not automatically loaded.

Shell utilities such as `pulso doctor`, `pulso now --json`, and `pulso play` remain
available for scripts. `pulso ui` explicitly opens the same default player.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Read the [architecture](docs/ARCHITECTURE.md), [roadmap](docs/ROADMAP.md), and
[contribution guide](CONTRIBUTING.md). Tests use synthetic data and fake engines;
they do not authenticate a real account or play music.

## License

[MIT](LICENSE). Soloist is Spotify's separate binary and is never bundled with
Pulso. Pulso is an independent project and is not affiliated with Spotify.
