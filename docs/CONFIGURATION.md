# Configuration

Pulso works without a configuration file. Everything you change in the app is
saved for you; the options below are for custom setups, scripts, and debugging.

## In the app

| View | Key | What it changes |
| --- | --- | --- |
| Settings | `t` | Color theme: Gruvbox Dark (default) or Classic |
| Settings | `v` | Playback bars beside Now Playing (also works from any view) |
| Local files | `−` / `+` | Volume for local files |
| Services | `Ctrl+L` | Connect or reconnect your Spotify account |
| Services | `Shift+K` | Save or replace the Soloist API key |
| Services | `e` | Restart Spotify audio |
| Services | `Shift+A` | Authorize audio again (librespot engine only) |

![Settings view](images/settings.svg)

**Services** shows each connected service and its state: the Spotify account,
the audio engine, the installed Soloist build and how long it has left, local
files on Linux, and whether a newer Pulso version is available.

## Command-line options and environment variables

Every option can also be set with its environment variable. An option on the
command line wins over the variable.

| Option | Variable | Default | Purpose |
| --- | --- | --- | --- |
| `--client-id` | `PULSO_SPOTIFY_CLIENT_ID` | Saved after first sign-in | Client ID of your Spotify developer app (never the client secret) |
| `--soloist-bin` | `PULSO_SOLOIST_BIN` | Installer copy, then `PATH` | Soloist executable to run |
| `--spotify-engine` | `PULSO_SPOTIFY_ENGINE` | `soloist` | Audio engine. `librespot` exists only in Linux builds with `--features librespot` |
| `--data-dir` | `PULSO_DATA_DIR` | Platform data folder | Spotify state, including credentials. Must be absolute |
| `--cache-dir` | `PULSO_CACHE_DIR` | Platform cache folder | Audio cache (256 MiB limit). Must be absolute |
| `--music-dir` | `PULSO_MUSIC_DIR` | Last folder you opened | Opens Local files at this folder (Linux) |
| | `PULSO_NO_UPDATE_CHECK` | Unset | Any value turns off the daily check for new versions |

`.env` files are not loaded. Pulso looks for Soloist in this order:
`--soloist-bin` / `PULSO_SOLOIST_BIN`, the copy installed by the installer, then `PATH`.

## Files and folders

Run `pulso paths` to print the exact locations on your computer:

```text
data=/home/you/.local/share/pulso/spotify
cache=/home/you/.cache/pulso/spotify
soloist_dir=/home/you/.local/share/pulso/bin
soloist=/home/you/.local/share/pulso/bin/soloist
soloist_version=1.4.0.32
soloist_days_left=84
```

| Platform | Data | Cache | Soloist copy |
| --- | --- | --- | --- |
| Linux | `$XDG_DATA_HOME/pulso/spotify` or `~/.local/share/pulso/spotify` | `$XDG_CACHE_HOME/pulso/spotify` or `~/.cache/pulso/spotify` | `~/.local/share/pulso/bin` |
| macOS | `~/Library/Application Support/Pulso/spotify` | `~/Library/Caches/Pulso/spotify` | `~/Library/Application Support/Pulso/bin` |
| Windows | `%LOCALAPPDATA%\Pulso\data\spotify` | `%LOCALAPPDATA%\Pulso\cache\spotify` | `%LOCALAPPDATA%\Pulso\bin` |

Inside the data folder:

| File | Contents |
| --- | --- |
| `preferences.json` | Theme, playback bars, local volume, and last local folder |
| `web-client.json` | The Spotify app's Client ID |
| `web-token.json` | Spotify sign-in tokens |
| `update-check.json` | When Pulso last checked for a new version, and the result |
| `credentials/`, `soloist.pid`, `ws.*` | Soloist's own state and its local control address |
| `native/` | The librespot audio session (librespot engine only) |

On Linux and macOS, files with credentials are created with owner-only
permissions (`0600`, folders `0700`) and replaced atomically. Tokens never
appear in process arguments or logs. To sign out completely, quit Pulso and
delete the data folder.

`preferences.json` can be edited by hand while Pulso is closed. Unknown keys
are kept, so newer versions do not lose your settings:

```json
{
  "theme": "gruvbox",
  "show_waveform": true,
  "local_volume": 80,
  "local_folder": "/home/you/Music"
}
```

`theme` accepts `gruvbox` or `classic`.

## Audio engines

| Engine | Platforms | Notes |
| --- | --- | --- |
| Soloist (default) | Linux, Apple Silicon macOS, Windows x64 | Spotify's separate program. Needs Premium and a Soloist API key. Up to 24-bit / 44.1 kHz lossless when Spotify provides it |
| librespot (optional) | Linux | Embedded in Pulso when built with `--features librespot`. Requests 320 kbps lossy streams. Uses its own browser authorization |

### Building with librespot

librespot is not part of the default build, and the installer does not include it.
Its dependency tree currently carries RustSec advisories that have no compatible
fix: `rsa` 0.9 (RUSTSEC-2023-0071), `rustls` 0.22 and `rustls-webpki` 0.102
(certificate and key-exchange issues), and `quick-xml` 0.38 (denial of service).
None of them are in the default build; CI checks that build with cargo-deny.

If you accept that risk on Linux, build and select it with:

```sh
cargo install --path . --locked --features librespot
pulso --spotify-engine librespot
```

`PULSO_SPOTIFY_ENGINE=librespot` works too. Builds without the feature reject the value.

## Network access

Pulso connects only to:

| Host | Why |
| --- | --- |
| `accounts.spotify.com` | Spotify sign-in (OAuth with PKCE) |
| `api.spotify.com` | Search and your library. Your access token is sent only here |
| `*.scdn.co` | Album artwork |
| `api.github.com` | Once a day, the list of Pulso release tags. Turn off with `PULSO_NO_UPDATE_CHECK=1` |
| `127.0.0.1` | The sign-in callback (port 8898) and the local Soloist control connection |

Soloist (and librespot, when built in) connect to Spotify for playback. The installer also
downloads Rust, build tools, and Soloist, each after asking.

## Shell commands

Running `pulso` opens the player. These commands help with scripts and diagnostics:

| Command | Purpose |
| --- | --- |
| `pulso doctor` | Check Soloist, the audio session, and the engine connection |
| `pulso paths` | Print folders and the Soloist build (key=value lines) |
| `pulso now [--json]` | Current track and playback state |
| `pulso play [link]`, `pause`, `next`, `prev` | Transport controls |
| `pulso seek <seconds>`, `volume <0-100>` | Position and volume |
| `pulso queue [limit]`, `enqueue <link>` | Show or add to the queue |
| `pulso shuffle on\|off`, `repeat off\|all\|one` | Playback modes |
| `pulso spotify setup [--stdin]` | Save the Soloist API key (hidden prompt, or from a secret manager) |

Run `pulso --help` or `pulso <command> --help` for every option.
