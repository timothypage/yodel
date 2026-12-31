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
- Multiple channels in a simple tree, Slack-ish
- Key-pair identities (SSH-style): your public key *is* your account;
  first join gated by an invite token. No passwords, no email.
- Single server binary + SQLite file + blob directory. That's the whole
  deployment.

## Architecture (high level)

```
┌─ Tauri client ─────────────────────┐        ┌─ yodel-server (single binary) ─┐
│ WebView UI (channel tree, chat)    │        │  QUIC listener (one UDP port)  │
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
- **SQLite + blobs on disk** for persistence. `rusqlite`, no ORM.

## Workspace layout

```
yodel/
├── Cargo.toml            # workspace
├── crates/
│   ├── yodel-proto/      # shared protocol types + framing (serde)
│   ├── yodel-server/     # the single-binary server
│   └── yodel-cli/        # headless client; dev tool now, rust core of the Tauri app later
└── DESIGN.md
```

## Roadmap

| Ver | Milestone | Proves |
|-----|-----------|--------|
| **v0** | **Text chat over QUIC, CLI client, one channel** | **transport, protocol, framing, server session model** |
| v1  | Voice: capture → Opus → datagram → route → playback, PTT | the entire audio pipeline (hardest milestone) |
| v2  | Channel tree, join/switch, SQLite persistence, chat history | data model |
| v3  | Tauri UI: sidebar, chat pane, talking indicators, mute/deafen | product shape |
| v4  | Image sharing: blob upload/fetch, inline display | blob streams |
| v5  | Polish: VAD, per-user volume, invite links, TOFU cert pinning, deploy docs | shippable |

Rule of thumb: **v1 (audio) happens in the terminal, before any UI exists.**
Real-time audio is much easier to debug without a webview in the way.

---

# v0 Spec — "two terminals talking"

## Goal

Two people run `yodel-cli connect <host>`, type messages, and see each
other's messages, joins, and leaves — over QUIC, using the real protocol
crate that later versions build on.

**Definition of done:** demo on two machines (or two terminals) via
`yodel-server` with zero config files.

## Scope

In:

- `yodel-proto`: message enums, wire framing, protocol version
- `yodel-server`: QUIC endpoint, self-signed cert generation, session
  registry, one hardcoded channel ("lobby"), chat broadcast
- `yodel-cli`: connect, pick a nickname, send/receive chat, see join/leave
- Graceful-ish disconnects (Ctrl-C shouldn't wedge the server)

Out (deliberately):

- Voice, audio, anything with a sound card
- SQLite / persistence — chat history dies with the server process
- Multiple channels, permissions, identities, invite tokens
- Cert verification (client skips TLS verification in v0; TOFU comes in v5)
- Reconnect logic, rate limiting, message length policing beyond a sanity cap

## Crate: `yodel-proto`

Shared by server and client. Opens no sockets and doesn't depend on quinn —
just types and framing, generic over tokio's `AsyncRead`/`AsyncWrite`.

### Wire format

Every control message is a frame on a QUIC stream:

```
┌────────────────┬─────────────────────────┐
│ u32 LE length  │  postcard-encoded body  │
└────────────────┴─────────────────────────┘
```

- `postcard` for encoding (compact, serde-native). If debugging gets
  painful, swap to JSON behind the same encode/decode functions — that's
  why framing lives in one place.
- Max frame size: 64 KiB in v0 (chat only). Reject larger frames.

### Messages

```rust
pub const PROTO_VERSION: u16 = 0;

/// client → server
#[derive(Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { proto_version: u16, nickname: String },
    Chat { text: String },
}

/// server → client
#[derive(Serialize, Deserialize)]
pub enum ServerMsg {
    /// reply to Hello; `users` is everyone here, including the new user
    /// (look up `user_id` to learn your final nickname)
    Welcome { user_id: u64, users: Vec<User> },
    /// Hello rejected (version mismatch, invalid nickname)
    Rejected { reason: String },
    Chat { from: u64, text: String, ts_unix_ms: u64 },
    UserJoined { user: User },
    UserLeft { user_id: u64 },
}

#[derive(Serialize, Deserialize, Clone)]
pub struct User {
    pub id: u64,        // server-assigned, per-session (no identity in v0)
    pub nickname: String,
}
```

Notes:

- `user_id` is ephemeral in v0. Key-pair identity replaces it later without
  changing the message shapes much.
- Timestamps are server-assigned. Clients never set time.
- Nickname rules: 1–32 chars, trimmed, non-empty, unique per server (server
  appends `-2` etc. on collision rather than rejecting — friendlier). The
  suffixed name still fits in 32 chars; the base is truncated if needed.
- `Chat` is sent to everyone including its sender, so all clients see the same
  order and timestamps.

### Framing API (the part everything reuses)

```rust
pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> Result<()>;
pub async fn read_msg<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<Option<T>>;
// Ok(None) = peer finished the stream cleanly
```

## Connection lifecycle

1. Client resolves `host:port` (default port: **5316**) and opens a QUIC
   connection. ALPN: `yodel/0`, fixed for all of v0; `PROTO_VERSION` does the
   version check, so mismatches get a readable `Rejected`, not a TLS error.
   The client sends keep-alives every 5s; the idle timeout is 15s.
2. Client opens **one bidirectional stream** — the *control stream* — and
   sends `Hello`.
3. Server replies `Welcome` (or `Rejected`, then closes).
4. Server announces `UserJoined` to everyone else.
5. Chat flows both ways on the control stream until either side closes.
6. On disconnect (clean close, timeout, error — all the same to us),
   server broadcasts `UserLeft`.

One stream, both directions, for the whole session. Voice datagrams and
blob streams slot in beside it later without touching this.

## Crate: `yodel-server`

```
yodel-server [--listen 0.0.0.0:5316]
```

- On startup, generate an in-memory self-signed cert via `rcgen`
  (no cert files on disk in v0), bind the `quinn` endpoint, log
  "listening on ...".
- **Session model:** one tokio task per connection.
  - Shared state: `Arc<Mutex<ServerState>>` where
    `ServerState { next_user_id, sessions: HashMap<u64, SessionHandle> }`
    and `SessionHandle { user: User, tx: mpsc::Sender<ServerMsg> }`.
  - Each connection task splits into: a **read loop** (control stream →
    handle `ClientMsg`) and a **write loop** (drain its `mpsc::Receiver`
    → control stream). Broadcasting = iterate sessions, `try_send` to each.
  - `try_send` + a bounded channel (e.g. 256): if a client can't keep up
    with *text chat*, drop it. Never let one slow client block the lock.
- Hardcoded single channel; every connected user is in it.
- Log with `tracing` + `tracing-subscriber` (joins, leaves, errors —
  not message contents by default).

## Crate: `yodel-cli`

```
yodel-cli --nick tim <host[:port]>
```

- Connects (TLS verification disabled via a custom `rustls` verifier —
  loudly marked `// v0 ONLY, replaced by TOFU pinning in v5`).
- Sends `Hello`, prints the `Welcome` roster.
- Then two tasks:
  - stdin lines → `Chat` (a plain read-line loop is fine in v0;
    fancy TUI is a non-goal)
  - incoming `ServerMsg` → stdout:
    `[14:02:11] tim: hello`, `* nova joined`, `* nova left`
- Ctrl-C closes the connection cleanly.

## Dependencies

| Crate | Why |
|-------|-----|
| `tokio` | async runtime |
| `quinn` | QUIC |
| `rustls`, `rcgen` | TLS, self-signed cert (using `aws-lc-rs`, which needs a C compiler) |
| `serde`, `postcard` | message encoding |
| `anyhow` | error handling (fine for now; `thiserror` in `yodel-proto` if it grows) |
| `tracing`, `tracing-subscriber` | logging |
| `clap` | CLI args |
| `jiff` | local time in the CLI |

## Build order (suggested commits)

1. Workspace scaffolding; empty crates compile.
2. `yodel-proto`: messages + framing + round-trip unit tests
   (encode → decode over an in-memory buffer).
3. `yodel-server`: accept connections, complete Hello/Welcome, log joins.
4. `yodel-cli`: connect + handshake; two clients see each other join.
5. Chat broadcast end-to-end.
6. Disconnect handling (`UserLeft`, no wedged tasks, no panics on abrupt drop).
7. Nickname collision handling + frame-size cap + version check.

## Acceptance checklist

- [x] `cargo run -p yodel-server` starts with no config
- [x] Two `yodel-cli` instances chat with each other
- [x] Client A sees B join and leave
- [x] Killing a client (SIGKILL) removes it server-side within QUIC idle
      timeout, and others see `UserLeft`
- [x] Mismatched `PROTO_VERSION` gets a readable `Rejected` message
- [x] `yodel-proto` round-trip tests pass

## Known v0 debts (intentional)

- TLS verification disabled client-side → **v5 TOFU pinning**
- Chat history not persisted → **v2 SQLite**
- Single hardcoded channel → **v2**
- Ephemeral identity → **v2/v5 key-pair identity**
