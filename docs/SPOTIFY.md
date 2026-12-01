# Spotify setup

## Two credentials, two purposes

Pulso uses the official Soloist engine for audio and Spotify's Web API for search
and personal library data. The audio key you already saved remains valid.

| Credential | Purpose | Where to enter it |
| --- | --- | --- |
| Soloist API key | Official playback engine | Settings (6), then Shift+K |
| Web API Client ID | Catalog OAuth application identity | Enter on the sign-in prompt, or Ctrl+L |
| User authorization | Search and personal library access | Approve access in the browser on the same computer |

Never enter a Client Secret; PKCE does not need one.

## Install the audio engine

Download Soloist 1.4+ directly from Spotify's
[official downloads](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
and put it on PATH, or set `PULSO_SOLOIST_BIN`. Do not copy its binary into this
repository or Pulso release archives. Linux needs PipeWire or PulseAudio.

Run `pulso`. The application manages the engine itself. In Settings, save your
Soloist API key if you have not already done so. For the first audio connection,
select **Pulso** in Spotify's device picker on the same local network. Pairing is
an upstream requirement separate from the catalog OAuth sign-in.

Normal use needs no second terminal. Quitting stops the engine Pulso started.
If you deliberately attach to an externally started engine, Pulso leaves it alone.
If an old `pulso spotify start` command is running, stop it before using the
integrated player for the normal managed-engine lifecycle.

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

Search with `/`, press Enter to submit, navigate the results, and press Enter to
play a track or open a collection. Use `a` to enqueue a selected track. Press `?`
for the complete control list. Playlist-item access can return 403 for playlists
you do not own or collaborate on under Spotify's current API rules.

Enable Lossless for the Pulso Connect device in Spotify's quality settings where
available. The engine supports up to 24-bit/44.1 kHz with Premium. Pulso does not
currently verify the delivered stream's format. Audio-server PCM format and a
selected quality preference do not prove source quality or the final output path.

A suitable wired output/DAC is needed when verifying the complete signal path.
Do not treat a lossless source as proof that a Bluetooth connection is lossless.

## Local files and troubleshooting

State defaults to `~/.local/share/pulso/spotify`; cache defaults to
`~/.cache/pulso/spotify`, with XDG/environment/CLI overrides supported. The public
Client ID is in `web-client.json`; OAuth tokens are in private `web-token.json`.
Soloist owns its own audio credentials. Do not publish these directories.

Audio messages are kept in `player-engine.log` in the cache directory. This is
local diagnostic data and may contain account or track metadata. The player
shows concise errors without overwriting the terminal interface.

| Symptom | Action |
| --- | --- |
| No engine | Install Soloist 1.4+, then Settings → e to retry. |
| Audio not paired | Select Pulso once in Spotify's device picker. |
| Search requires account | Ctrl+L and complete catalog authorization. |
| Invalid redirect | Check the exact URI, including port and path, in app settings. |
| Port 8898 is in use before the browser opens | Close the other sign-in attempt or free the port, then retry with Ctrl+L. |
| Playlist 403 | Try a playlist you own or collaborate on. |
| Rate limit | Wait for the displayed Retry-After period. |
| Engine expired | Update Soloist from Spotify, then reopen Pulso. |

Soloist builds currently expire 90 days after their build date. Keep the same
state directory when updating. Pulso never installs an autostart service.

## Official references

- [Soloist getting started](https://developer.spotify.com/documentation/soloist/tutorials/getting-started)
- [Soloist local API](https://developer.spotify.com/documentation/soloist/reference/websocket-api)
- [Web API PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow)
- [Quota modes](https://developer.spotify.com/documentation/web-api/concepts/quota-modes)
- [Playlist items](https://developer.spotify.com/documentation/web-api/reference/get-playlists-items)
