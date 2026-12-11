# Chatterino in Rust: roadmap

This repository is being rebuilt in Rust. The original C++/Qt source stays in
`src/` as the reference implementation until the Rust version reaches parity,
then it will be removed. The Rust code lives in the Cargo workspace at the repo
root (`Cargo.toml`, `crates/`).

## Stack

| Concern             | Choice                                                                               | Why                                                                                                                                |
| ------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------- |
| GUI                 | [egui](https://github.com/emilk/egui) via `eframe` (wgpu backend)                    | Chatterino is mostly one large custom-drawn chat view; immediate mode makes that easy and builds on Windows with no C++ toolchain. |
| Async runtime       | `tokio`                                                                              | Standard for networking; the GUI thread talks to it over channels.                                                                 |
| Twitch chat         | IRC over WebSocket (`tokio-tungstenite` + `rustls`) to `irc-ws.chat.twitch.tv`       | Same protocol Chatterino uses today.                                                                                               |
| Twitch events / API | Helix REST (`reqwest`), EventSub WebSocket                                           | Replaces PubSub, which Twitch has shut down.                                                                                       |
| Emotes              | BTTV, FFZ, 7TV REST + 7TV EventAPI; images decoded with `image` (GIF/WebP animation) | Same providers as Chatterino.                                                                                                      |
| Settings            | `serde` + JSON, compatible import of Chatterino's `settings.json` where practical    | Lets users bring their tabs and highlights over.                                                                                   |
| Credentials         | `keyring` (Windows Credential Manager, macOS Keychain, Secret Service)               | Matches Chatterino's keychain use.                                                                                                 |
| Plugins             | Lua via `mlua`                                                                       | Chatterino's plugin system is Lua.                                                                                                 |
| Logging             | `tracing`                                                                            |                                                                                                                                    |

## Workspace layout

| Crate                  | Purpose                                                     | Status  |
| ---------------------- | ----------------------------------------------------------- | ------- |
| `chatterino-irc`       | IRCv3 parsing/serialization, no networking                  | Done    |
| `chatterino-twitch`    | Twitch IRC connection, typed chat events, reconnects        | Done    |
| `chatterino-cli`       | Terminal tool that prints chat, for testing the core        | Done    |
| `chatterino-core`      | Message model, channels, highlights, settings               | Started |
| `chatterino-providers` | Emote/badge providers (Twitch, BTTV, FFZ, 7TV), image cache | Phase 3 |
| `chatterino-app`       | The egui desktop app (`chatterino` binary)                  | Started |

## Phases

1. **Foundation**: workspace, CI, IRC parser, Twitch IRC connection
   (anonymous read, join/part, PING/PONG, reconnect with backoff), and a
   small CLI that prints a channel's chat.
2. **Minimum usable client**: egui window with tabs and one chat view per
   tab, message layout with usernames, colors and badges, virtualized
   scrolling, input box. Login with a Twitch token, sending messages.
3. **Emotes and rich messages**: Twitch, BTTV, FFZ and 7TV emotes (animated),
   emoji, badges, links, replies/threads, mentions, image cache on disk.
4. **Chatterino layout**: splits within tabs, drag and drop, popups
   (user card, emote picker, reply thread), search, settings window,
   window layout persistence.
5. **Moderation and live data**: EventSub (follows, raids, channel points,
   AutoMod), mod actions and buttons, timeouts/bans display, live status,
   chatter list, commands (`/ban`, `/timeout`, custom commands).
6. **Power features**: highlights and ignores with regex, filters, logging to
   disk, notifications, streamer mode, multiple accounts, Lua plugins,
   importing Chatterino settings.
7. **Release**: installers (Windows first), auto-update, retire the C++
   source.

Each phase ships as a series of small reviewable pull requests.

## Building

```sh
cargo test --workspace
cargo run -p chatterino-cli -- pajlada     # print a channel's chat
cargo run -p chatterino-app -- pajlada     # open the desktop app with a tab

# Offline UI development against a fake chat server:
cargo run -p chatterino-twitch --example fake_twitch
CHATTERINO_IRC_URL=ws://127.0.0.1:6680 cargo run -p chatterino-app -- demo
```
