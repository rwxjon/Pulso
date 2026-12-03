# Spotify setup

## Catalog and audio permissions

Pulso uses the Spotify Web API for search and library and Spotify Soloist for
Premium audio playback. Those connections are set up separately.

| Permission | How to authorize |
| --- | --- |
| Search and library | Press Ctrl+L and confirm your Spotify developer app's public Client ID |
| Audio | Select Pulso once from the Spotify mobile app's device picker |

## Connect search and your library

Create a Spotify application in the
[developer dashboard](https://developer.spotify.com/dashboard), enable Web API,
and register exactly:

```text
http://127.0.0.1:8898/callback
```

Use the app owner's Premium account. Other users may need to be explicitly added
in Spotify's development-mode settings. Public application distribution has
separate Spotify access requirements; a working developer account is not proof
that arbitrary accounts can use the same application.

When signed out, Search, Liked songs, Playlists, and Recently played show a
sign-in prompt. Press **Enter** on the prompt or **Ctrl+L** to connect. Enter
your public Client ID if the field is empty, then press Enter. Keep Pulso open
and approve access in the browser on the same computer. The browser redirects
to the local address above and tells you to return to Pulso. The terminal
confirms when Spotify sign-in is complete.

If your browser runs on another computer, paste the full return URL into
Pulso's waiting dialog and press Enter. The URL contains a temporary code.

Press **Esc** in Pulso to cancel while waiting for the browser. The sign-in
attempt expires after five minutes. Start a fresh attempt with **Ctrl+L**.

Tokens are stored privately and refreshed automatically. Reconnect with Ctrl+L
if Spotify revokes the authorization. The requested scopes are read-only library,
private/collaborative playlists, and recent playback. Search does not require
write access to your library.

## Pair Soloist and play

1. Install [Spotify Soloist](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   1.4 or later; the [installer](INSTALL.md) downloads it for you. Open Pulso.
   Pulso launches Soloist when using Spotify and closes it on exit. On the
   Windows preview, the executable is named `soloist.exe`.
2. If you have not saved the Soloist API key, open **Services** and press
   **Shift+K**. The input is masked. Pulso also reuses a key saved with
   `pulso spotify setup`.
3. Keep Pulso open and use the Spotify mobile app on the same Wi-Fi network.
   Start a song, open **Connect to a device**, and select **Pulso**. Soloist
   saves the session for subsequent launches.

The Spotify web player can use Spotify Connect devices that already have a
session. Use the mobile app for the first pairing. On iOS, allow Spotify
access to the local network if prompted.

Search with `/` and press **Enter** to submit. Press **Enter** on any track to
play it, or **Ctrl+Enter** on an album or playlist to start the full collection.
If you opened a collection, **Ctrl+Enter** on one of its tracks starts the
collection from the beginning with Soloist. Press **a** to add tracks to the
queue. Open **Queue (4)** for the upcoming order. **?** shows the shortcuts.
The playback strip provides clickable controls and a seek bar. Playlist-item
access can return 403 for playlists you do not own or collaborate on.

Soloist supports up to 24-bit / 44.1 kHz lossless playback with Premium. Choose
the streaming quality for the device in Spotify's settings. Pulso does not
display the delivered stream format.

## Optional librespot engine on Linux

librespot is only in builds made with `--features librespot`; see
[Building with librespot](CONFIGURATION.md#building-with-librespot) for the
security trade-off. Launch with `pulso --spotify-engine librespot` to use it.
Select a track and approve playback in the browser. The playback callback
uses `http://127.0.0.1:5588/login`. This engine requests the 320 kbps lossy
Spotify format. Selecting a track inside an album or playlist plays the
collection from that track.

## Local files and troubleshooting

State defaults to `~/.local/share/pulso/spotify`. The catalog Client ID and
tokens use `web-client.json` and `web-token.json`. Soloist's private state
uses the Spotify data directory. Librespot keeps its audio session in the
`native` subdirectory. The default cache root is `~/.cache/pulso/spotify`.

| Symptom | Action |
| --- | --- |
| Search requires authorization | Press Ctrl+L to authorize the catalog. |
| Pulso does not appear in the web player's Connect menu | Pair first from the Spotify mobile app on the same Wi-Fi. |
| Pulso does not appear in the mobile app | Keep Pulso open, check both devices are on the same network, and allow local-network access for Spotify on iOS. |
| Soloist needs a key | Open Services and press Shift+K. |
| Spotify refused pairing (`session_access_denied`) | Try a current [Soloist API key](https://developer.spotify.com/dashboard/soloist) from your Premium account. The maintainer recovered by generating a new key after creating the Web API app. Save it with Shift+K in Services, then pair again. |
| Librespot requires authorization | Press Enter on a track and approve audio. Use Services → Shift+A to authorize it again. |
| Audio connection failed | Open Services and press e to retry. With Soloist this restarts the running engine and reuses its saved session. |
| Spotify refused the audio key (0 1) | Check [librespot's account compatibility notice](https://github.com/librespot-org/librespot#readme). A local FLAC in view (7) can help verify the audio output. |
| Spotify did not return the audio key in time | Check the network connection and retry the track. |
| Spotify did not offer a supported audio format | Try another Spotify track. |
| Playback starts silently | Check the default sound output. On Linux, also check the PulseAudio or PipeWire-Pulse session. |
| Port in use | Retry after freeing 8898 for catalog sign-in or 5588 for librespot audio. |
| Playlist 403 | Since February 2026, Spotify only lets apps list the tracks of playlists you own or collaborate on. Go back, press **m** on the playlist, and choose **Play from the start** to play it anyway. |

## Official references

- [librespot](https://github.com/librespot-org/librespot)
- [Soloist authentication](https://developer.spotify.com/documentation/soloist/concepts/authentication)
- [Spotify Connect troubleshooting](https://support.spotify.com/es/article/spotify-connect/)
- [Web API PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Quota modes](https://developer.spotify.com/documentation/web-api/concepts/quota-modes)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
