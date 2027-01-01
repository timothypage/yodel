# Yodel

A tiny, self-hostable voice + chat server (think TeamSpeak/Slack lite) for a
handful of friends. No accounts, no EULA scroll-boxes, one binary, one port.

## Why

- **Learning Rust.** The fun parts — async networking, a custom protocol,
  real-time audio — all live in Rust.
- **Self-hosting simplicity is the product.** If setup is harder than
  "run one binary, forward one UDP port, share a link," it's a bug.
- **Small by design.** Target is ~5 concurrent users. No sharding, no
  clustering, no federation. Boring tech everywhere it doesn't hurt.

## What it will do (eventually)

- Voice chat in channels (push-to-talk first, VAD later)
- Text chat with history and image sharing, per channel
- Multiple channels in a flat list, Slack-ish
- Key-pair identities (SSH-style): your public key *is* your account;
  first join gated by an invite token. No passwords, no email.
- Single server binary + SQLite file + blob directory. That's the whole
  deployment.

## Architecture (high level)

```
┌─ Tauri client ─────────────────────┐        ┌─ yodel-server (single binary) ─┐
│ WebView UI (channel list, chat)    │        │  QUIC listener (one UDP port)  │
│   ↕ tauri commands/events          │  QUIC  │  ├ control streams (chat/state)│
│ Rust core:                         │ ◄────► │  ├ voice datagrams → router    │
│   cpal audio ↔ opus ↔ net          │        │  └ blob streams (images)       │
└────────────────────────────────────┘        │  SQLite (users, msgs, blobs)   │
                                              └────────────────────────────────┘
```

Key decisions:

- **QUIC for everything** (via `quinn`). One UDP port. TLS built in
  (self-signed cert, trust-on-first-use like SSH). Reliable streams for
  control/chat/images; unreliable datagrams for voice.
- **Server relays voice, never decodes it.** Clients send Opus frames;
  the server re-addresses them to everyone else in the channel (SFU-style).
- **Opus** for audio. 48 kHz, 20 ms frames. Non-negotiable, everyone uses it.
- **Tauri over Electron** for the GUI client: same web-UI model, but the
  backend process is Rust, so audio + networking stay in one language and
  we're not locked into browser networking (WebRTC).
- **SQLite + blobs on disk** for persistence. `rusqlite`, no ORM. It runs on a
  thread of its own, so that a slow disk can't interrupt voice.
- **A channel holds both voice and chat.** You are in one channel at a time for
  voice, but chat from every channel goes to every client, so a UI can show
  unread channels.

## Workspace layout

```
yodel/
├── Cargo.toml            # workspace
├── crates/
│   ├── yodel-proto/      # shared protocol types + framing (serde)
│   ├── yodel-audio/      # mic, speakers, Opus, jitter buffer; no networking
│   ├── yodel-server/     # the single-binary server
│   ├── yodel-client/     # connection, roster, and voice, shared by every client
│   └── yodel-cli/        # terminal client
└── DESIGN.md
```

## Roadmap

| Ver | Milestone | Proves |
|-----|-----------|--------|
| **v0** | **Text chat over QUIC, CLI client, one channel** | **transport, protocol, framing, server session model** |
| v1  | Voice: capture → Opus → datagram → route → playback, PTT | the entire audio pipeline (hardest milestone) |
| v2  | Channels, join/switch, SQLite persistence, chat history | data model |
| v3  | Tauri UI: sidebar, chat pane, talking indicators, mute/deafen | product shape |
| v4  | Image sharing: blob upload/fetch, inline display | blob streams |
| v5  | Polish: VAD, per-user volume, invite links, TOFU cert pinning, deploy docs | shippable |

Rule of thumb: **v1 (audio) happens in the terminal, before any UI exists.**
Real-time audio is much easier to debug without a webview in the way.