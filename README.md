# Pulso

🎵 Your music. Your terminal.

Pulso is a full-screen music player written in Rust. Open `pulso` and stay in one
terminal. Search Spotify, browse your library, manage the queue, or play local
FLAC, MP3, and Ogg Vorbis files.

## Quick start

Clone the repository and run the installer. It checks what is missing (Rust,
the C build tools, Spotify Soloist), asks before installing each piece, builds
Pulso, and tells you the last steps.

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

Then open a new terminal and run `pulso`. Spotify playback needs Premium, a
Soloist API key, and a Spotify developer app; the installer prints the links.
Use `--dry-run` (`-DryRun` on Windows) to see what it would do first. See the
[installation guide](docs/INSTALL.md) for manual steps, updates, and uninstalling.

Linux is the tested desktop target. Apple Silicon macOS and x64 Windows are a
Spotify preview: real-account pairing and playback there still need verification.
Local playback, the embedded librespot engine, and system media keys are Linux features.
Spotify does not publish Soloist for Intel Macs.

## Inside Pulso

- **Search:** tracks, albums, artists, and playlists. Open collections, play results,
  and filter the items loaded in any list.
- **Liked songs, playlists, recently played:** your real Spotify library, with pagination.
- **Queue:** upcoming tracks in playback order. Add a song with `a` or skip to
  the next queued track with `n`.
- **Now playing:** title, artist, album, available Spotify artwork, elapsed time,
  progress, volume, shuffle, and repeat.
- **Settings:** connect the catalog, authorize playback, and retry audio.
- **Local files:** browse folders and play mono or stereo FLAC, MP3, and Ogg Vorbis
  with embedded tags.
- **Keyboard and mouse:** arrows or Vim-style movement, scrolling, selection, and shortcuts.

Pulso starts with [Gruvbox Dark](https://github.com/morhetz/gruvbox). In
Settings (**6**), press **t** to switch between Gruvbox and Classic. Pulso
remembers the selected theme.

Network requests and audio events are processed outside the drawing loop. Pulso
updates progress twice per second, or up to ten times per second while the
playback bars are visible. Local audio bars show the signal level from decoded
audio. Spotify bars are a playback animation.
Press **v** to hide or show the bars. Pulso remembers the setting.

## Play local files

Press **7** for Local files. Open a folder with **Ctrl+O** and press **Enter**
on an audio file to play it. **Space** pauses or resumes, **← / →** seek, and
**− / +** adjust volume. Press **Backspace** to open the parent folder.
Pulso remembers the local volume and the last folder you opened while browsing.

Open the browser directly with `pulso --music-dir ~/Music`, or set
`PULSO_MUSIC_DIR`. Local playback uses the default audio output and works
with the Spotify account disconnected.

## Spotify setup

1. **Connect search and your library.** On first launch, Search shows a Spotify
   sign-in prompt. Press **Enter** on the prompt or **Ctrl+L** to begin. Confirm
   your Spotify Web API application's public Client ID, approve access in the
   browser on the same computer, then return to Pulso.
2. **Pair audio.** If prompted for a Soloist API key, open Settings (**6**) and
   press **Shift+K**. Keep Pulso open and use the Spotify mobile app on the same
   Wi-Fi network. In the app's device picker, select **Pulso**. Pulso reuses
   the saved session on later launches.
   Select a track in the terminal and press **Enter** to play it.

Register this exact redirect URI in your Spotify application:

```text
http://127.0.0.1:8898/callback
```

Pulso receives the browser's redirect automatically on that local address and
confirms sign-in in the terminal. It refreshes your session on later launches.

See the [Spotify guide](docs/SPOTIFY.md) for requirements and troubleshooting.

## Controls

| Key | Action |
| --- | --- |
| `/` | Focus search; Enter submits, Esc cancels |
| `1`–`7` | Search, liked songs, playlists, queue, recent, settings, local files |
| `Tab` | Switch sidebar / results |
| `↑` / `↓`, `j` / `k` | Move selection |
| `Enter` | Start sign-in at the setup prompt, open a collection, or play a track |
| `Ctrl+Enter` | Play selected collection where the terminal supports it |
| `Backspace` | Previous collection |
| `PageDown` | Move down / load the next page |
| `f` | Filter loaded items by title, artist, or album. Enter keeps the filter, Esc clears it |
| `m` / `M` | Open available actions for the selected or now-playing item |
| `[` / `]` | Previous / next search category |
| `Space` | Play / pause |
| `n` / `p` | Next / previous track |
| `←` / `→` | Seek backward / forward 10 seconds |
| `−` / `+` | Volume down / up |
| `s` / `r` | Shuffle / cycle repeat mode |
| `v` | Show or hide playback bars |
| `c` | Open the playing track's cover when available |
| `t` in Settings | Switch between Gruvbox and Classic |
| `a` | Add selected track to queue |
| `Ctrl+L` | Connect or reconnect catalog account |
| `Ctrl+O` | Open a folder in Local files, or a Spotify link in other views |
| `Ctrl+R` | Reload the current catalog view |
| `?` | Help |
| `q` / `Ctrl+C` | Quit |

The playback strip also has clickable controls. Click the progress bar to
seek directly. **Loop** cycles through off, collection, and single-track repeat.
Album artwork uses native terminal graphics when running directly in a
recognized terminal such as Kitty, Ghostty, WezTerm, or Foot. Other terminals
use colored text cells. Press **c** for a larger view in either mode.
While a filter is active, **PageDown** can load the next catalog page and apply
the same filter to it. Copying a Spotify link from the actions menu requires
terminal clipboard support (OSC 52).

On Linux desktops with an MPRIS-compatible media controller and a D-Bus session,
hardware media keys control Pulso while its terminal is open.

## Quality

Soloist supports up to 24-bit / 44.1 kHz lossless playback with Premium.
Choose the device quality in Spotify. Pulso's playback controls do not report
the delivered stream quality. The optional `--spotify-engine librespot` requests
Spotify's 320 kbps lossy quality setting.

Local audio is decoded at its source sample rate and sent as 32-bit integer PCM.
The header shows the codec and sample rate, plus the source bit depth for FLAC
when available. System mixing, volume, and audio hardware determine the final output.

## Configuration and development

Terminal preferences are kept in `preferences.json` in the state directory.

| Platform | State | Audio cache |
| --- | --- | --- |
| Linux | `$XDG_DATA_HOME/pulso/spotify` or `~/.local/share/pulso/spotify` | `$XDG_CACHE_HOME/pulso/spotify` or `~/.cache/pulso/spotify` |
| macOS | `~/Library/Application Support/Pulso/spotify` | `~/Library/Caches/Pulso/spotify` |
| Windows | `%LOCALAPPDATA%\Pulso\data\spotify` | `%LOCALAPPDATA%\Pulso\cache\spotify` |

Pulso limits the audio cache to 256 MiB by default. Set `PULSO_SOLOIST_BIN`,
`PULSO_DATA_DIR`, `PULSO_CACHE_DIR`, or `PULSO_SPOTIFY_CLIENT_ID` to override defaults.
`.env` files are not automatically loaded.

On Linux, set `PULSO_SPOTIFY_ENGINE=librespot` to change the audio engine.
`pulso ui` explicitly opens the same default player. Soloist shell utilities
such as `pulso now --json` and `pulso play` are also available.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Read the [architecture](docs/ARCHITECTURE.md), [roadmap](docs/ROADMAP.md), and
[contribution guide](CONTRIBUTING.md). Tests use synthetic data;
they do not authenticate a real account or play music.

## License

[MIT](LICENSE). Soloist is Spotify's separate binary and is never bundled with
Pulso. Pulso is an independent project and is not affiliated with Spotify.
