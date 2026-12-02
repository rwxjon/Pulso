# Pulso

🎵 Your music. Your terminal.

Pulso is a full-screen music player for the terminal, written in Rust. It is a
single interface for your music services: search, browse your library, manage
the queue, and control playback without leaving the terminal. It starts with
Spotify and local files; more services are on the [roadmap](docs/ROADMAP.md).

![Pulso playing a track from Liked songs](docs/images/player.svg)

<sub>Screenshots use sample data. They are generated from the real interface;
see [Development](#development).</sub>

## Features

- **Search** tracks, albums, artists, and playlists, and open any collection.
- **Your Spotify library:** liked songs, playlists, and recently played, with pagination.
- **Queue and playback:** play, pause, seek, volume, shuffle, repeat, and add to queue.
- **Now Playing** with album artwork (native graphics in Kitty, Ghostty, WezTerm,
  Foot and others), progress, and optional playback bars.
- **Services view** with each connected service and its state, and the actions to fix it.
- **Local files** on Linux: FLAC, MP3, and Ogg Vorbis with tags, in the same player.
- **Keyboard first**, with Vim-style movement, list filtering, item actions, and mouse support.
- **Linux media keys** through MPRIS, and shell commands for scripts.

| Search | Services | Keyboard help |
| --- | --- | --- |
| ![Searching albums](docs/images/search.svg) | ![Services view](docs/images/services.svg) | ![Keyboard shortcuts](docs/images/help.svg) |

## Requirements

- **Spotify Premium**, a free [Spotify developer app](https://developer.spotify.com/dashboard),
  and a [Soloist API key](https://developer.spotify.com/dashboard/soloist).
- A terminal of at least 72 × 22 characters.

| Platform | Status |
| --- | --- |
| Linux x86_64 / arm64 | Tested. Spotify, local files, and media keys |
| macOS Apple Silicon | Spotify preview; real-device verification pending |
| Windows x64 | Spotify preview; real-device verification pending |
| macOS Intel | Builds, but Spotify publishes no Soloist for it |

## Install

Clone the repository and run the installer. It checks what is missing (Rust,
the C build tools, Spotify Soloist), asks before installing each piece, builds
Pulso, and prints the last steps.

**macOS and Linux**

```sh
git clone https://github.com/rwxjon/Pulso.git
cd Pulso
./scripts/install.sh
```

**Windows** (PowerShell)

```powershell
git clone https://github.com/rwxjon/Pulso.git
cd Pulso
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1
```

Add `--dry-run` (`-DryRun` on Windows) to see what it would do first. The
[installation guide](docs/INSTALL.md) covers manual installation and uninstalling.

## First run

1. **Create a Spotify app** at <https://developer.spotify.com/dashboard> and add
   this redirect URI:

   ```text
   http://127.0.0.1:8898/callback
   ```

2. **Open a new terminal and run `pulso`.** Press **Enter** at the sign-in prompt,
   paste the app's Client ID (never the client secret), and approve access in the
   browser. Pulso picks up the response by itself.
3. **Add the Soloist key.** Open **Services** in the sidebar and press **Shift+K**.
4. **Pair once.** In the Spotify mobile app, on the same Wi-Fi, open the device
   picker and choose **Pulso**. Later launches reuse the session.

Select a track and press **Enter** to play it. See the [Spotify guide](docs/SPOTIFY.md)
for details and troubleshooting.

## Using Pulso

The sidebar lists the views with their number keys. Services and Settings sit
at the bottom.

| View | What it shows |
| --- | --- |
| Search | Search Spotify; `[` / `]` switches between tracks, albums, artists, and playlists |
| Liked songs, Playlists, Recently played | Your Spotify library |
| Queue | Upcoming tracks in playback order |
| Local files | Folders and audio files on this computer (Linux) |
| Services | Accounts, audio engine, Soloist build, and Pulso version |
| Settings | Theme, playback bars, and local volume |

Press **?** for every shortcut. The most used ones:

| Key | Action |
| --- | --- |
| `/` | Search |
| `Enter` | Open a collection or play a track |
| `Space` | Play / pause |
| `n` / `p` | Next / previous |
| `←` / `→` | Seek 10 seconds |
| `−` / `+` | Volume |
| `f` | Filter the loaded list |
| `m` | Actions for the selected item (open album or artist, copy link, queue) |
| `a` | Add to queue |
| `Tab` | Switch between sidebar and list |
| `q` | Quit |

The playback strip has clickable buttons, and clicking the progress bar seeks.

### Local files

On Linux, open **Local files**, press **Ctrl+O** to choose a folder, and **Enter**
on a file to play it. Start there directly with `pulso --music-dir ~/Music`.
Local playback works with the Spotify account disconnected.

## Configuration

Settings you change in the app are saved automatically. For custom folders, the
audio engine, environment variables, the files Pulso keeps, and the hosts it
connects to, see the [configuration guide](docs/CONFIGURATION.md).

## Updates

```sh
./scripts/install.sh --update
```

On Windows, use `-Update`. The update pulls the latest version (it stops if you
have local changes), rebuilds Pulso, and refreshes Soloist when its build is
close to expiring. Pulso shows in **Services** when a new version is available
and how many days the Soloist build has left; Soloist builds expire after 90 days.

## Audio quality

Soloist supports up to 24-bit / 44.1 kHz lossless playback with Premium; choose
the device quality in Spotify. Pulso does not report the delivered stream
quality. The optional librespot engine (Linux, built with `--features librespot`)
requests Spotify's 320 kbps lossy setting.
Local audio is decoded at its source sample rate and sent as 32-bit integer PCM.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Tests use synthetic data; they do not sign in to a real account or play music.
After changing the interface, regenerate the screenshots with
`cargo test screenshots -- --ignored`.

Read the [architecture](docs/ARCHITECTURE.md), [roadmap](docs/ROADMAP.md), and
[contribution guide](CONTRIBUTING.md).

## License

[MIT](LICENSE). Soloist is Spotify's separate program and is never bundled with
Pulso. Pulso is an independent project and is not affiliated with Spotify.
