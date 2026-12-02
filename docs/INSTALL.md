# Installing Pulso

Pulso is built from this repository. The installer scripts do every step for
you and ask before installing anything; the manual steps below do the same by hand.

| Platform | Status | Spotify audio |
| --- | --- | --- |
| Linux x86_64 / arm64 | Tested | Soloist (librespot with `--features librespot`) |
| macOS Apple Silicon | Preview, needs real-device verification | Soloist |
| macOS Intel | Builds; no Soloist build from Spotify | Not available |
| Windows x64 | Preview, needs real-device verification | Soloist |

## Installer

```sh
./scripts/install.sh            # macOS and Linux
```

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1   # Windows
```

`-ExecutionPolicy Bypass` applies only to that one PowerShell process; it does
not change your system policy.

What it does, in order:

1. Detects your system and stops with a clear message if it is not supported.
2. Checks each requirement and asks before installing the missing ones:
   - Rust, with the official [rustup](https://rustup.rs) installer. The exact
     Rust version comes from `rust-toolchain.toml`.
   - macOS: Xcode Command Line Tools (`xcode-select --install`).
   - Linux: a C compiler, `pkg-config`, and the PulseAudio headers, with apt,
     dnf, pacman, or zypper. This is the only step that uses `sudo`.
   - Windows: Visual Studio 2022 C++ Build Tools, with winget. Windows asks for
     administrator approval.
3. Builds and installs Pulso with `cargo install --path . --locked` into `~/.cargo/bin`.
4. Downloads [Spotify Soloist](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   from Spotify into Pulso's own folder (`pulso paths` shows it). Soloist is
   never bundled with Pulso. Spotify does not publish checksums, so the installer
   checks that the downloaded program runs.
5. Runs `pulso doctor` and prints the remaining steps.

It is safe to run again: steps that are already done are skipped.

| Option (sh / PowerShell) | Effect |
| --- | --- |
| `--yes` / `-Yes` | Answer yes to every prompt |
| `--dry-run` / `-DryRun` | Show what would be done without changing anything |
| `--no-soloist` / `-NoSoloist` | Do not download Soloist |
| `--update` / `-Update` | Pull the latest Pulso, rebuild it, and refresh Soloist if it expires soon |
| `--update-soloist` / `-UpdateSoloist` | Only download the current Soloist build |
| `--uninstall` / `-Uninstall` | Remove Pulso and its Soloist copy |

## Finish Spotify setup

These steps need your Spotify account, so no script can do them:

1. Create a Soloist API key with a Premium account at
   <https://developer.spotify.com/dashboard/soloist>.
2. Create a Spotify app at <https://developer.spotify.com/dashboard> and add the
   redirect URI `http://127.0.0.1:8898/callback`.
3. Open a new terminal and run `pulso`. Pulso asks for the app's Client ID; save
   the Soloist key in Services with **Shift+K**.

See the [Spotify guide](SPOTIFY.md) for pairing and troubleshooting.

## Updates

```sh
./scripts/install.sh --update
```

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Update
```

The update stops if you have uncommitted changes in the clone, shows the new
commits, and asks before applying them with `git merge --ff-only` (it never
merges or overwrites local work). It then rebuilds Pulso and downloads Soloist
only if it is missing or expires within 14 days.

### Notices inside Pulso

- **New version.** Once a day, in the background, Pulso reads the release tags
  of its GitHub repository. When a newer version exists, Services shows it with
  the update command. Pulso never downloads or installs anything by itself.
  Set `PULSO_NO_UPDATE_CHECK=1` to turn this check off.
- **Soloist expiry.** Each Soloist build expires 90 days after it was built.
  Services shows the installed build and the days it has left, and warns from
  14 days before. Download only the current Soloist with:

```sh
./scripts/install.sh --update-soloist
```

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -UpdateSoloist
```

## Manual installation

1. Install Rust from <https://rustup.rs>.
2. Install the build tools: Xcode Command Line Tools on macOS; the Visual Studio
   C++ Build Tools ("Desktop development with C++") on Windows; on Linux, a C
   compiler, `pkg-config`, and `libpulse-dev` (Debian/Ubuntu) or
   `pulseaudio-libs-devel` (Fedora).
3. Run `cargo install --path . --locked` in the repository.
4. Download Soloist for your system from Spotify's
   [downloads page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   and extract it into the `soloist_dir` folder printed by `pulso paths`.
   Alternatively put it on your `PATH`, or set `PULSO_SOLOIST_BIN` to the executable.
5. Run `pulso doctor`.

Pulso looks for Soloist in this order: `--soloist-bin` / `PULSO_SOLOIST_BIN`,
then `soloist_dir`, then your `PATH`.

## Uninstall

```sh
./scripts/install.sh --uninstall
```

This removes the `pulso` command and the Soloist copy. Your Spotify sign-in and
settings stay in the `data` and `cache` folders shown by `pulso paths`; delete
them to remove everything. Remove Rust with `rustup self uninstall`.
