# Spotify setup

## Catalog and audio permissions

Pulso uses the Spotify Web API for search and library, and embeds librespot
for Premium audio playback. Both permissions use browser authorization.

| Permission | How to authorize |
| --- | --- |
| Search and library | Press Ctrl+L and confirm your Spotify developer app's public Client ID |
| Audio | Select a track and press Enter, or open Settings (6) and press e |

Catalog authorization uses your Spotify developer app. Audio authorization
uses librespot's playback OAuth client and its own loopback return address,
`http://127.0.0.1:5588/login`.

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

## Playback and quality

Search with `/` and press Enter to submit. Open an album or playlist and press
Enter on a track to start the collection from that selection. Press `a` to add
a track to the manual queue. Pulso plays those tracks next, then continues the
collection. Open Queue (4) to see the upcoming order and press `n` to advance.
Press `?` for the complete control list. Playlist-item access can return 403 for playlists
you do not own or collaborate on under Spotify's current API rules.

The native engine requests 320 kbps lossy playback on Spotify Premium and
uses the system default PulseAudio or PipeWire-Pulse output. The account and
Spotify determine whether a stream is available.

## Local files and troubleshooting

State defaults to `~/.local/share/pulso/spotify`. The catalog Client ID and
tokens use `web-client.json` and `web-token.json`; the reusable audio session
lives in the private `native` directory. The audio cache defaults to
`~/.cache/pulso/spotify/native`.

| Symptom | Action |
| --- | --- |
| Search requires authorization | Press Ctrl+L to authorize the catalog. |
| Playback requires authorization | Press Enter on a track and approve audio. Use Settings → Shift+A to authorize it again. |
| Audio connection failed | Open Settings (6) and press e to retry. |
| Spotify refused the audio key (0 1) | Check [librespot's account compatibility notice](https://github.com/librespot-org/librespot#readme). A local FLAC in view (7) can help verify the audio output. |
| Spotify did not return the audio key in time | Check the network connection and retry the track. |
| Spotify did not offer a supported audio format | Try another Spotify track. |
| Playback starts silently | Check the default sound output and the PulseAudio or PipeWire-Pulse session. |
| Port in use | Retry after freeing 8898 for catalog sign-in or 5588 for audio. |
| Playlist 403 | Try a playlist you own or collaborate on. |

## Official references

- [librespot](https://github.com/librespot-org/librespot)
- [Web API PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Quota modes](https://developer.spotify.com/documentation/web-api/concepts/quota-modes)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
