# v3 Spec — "a window to talk in"

## Goal

Yodel gets a desktop app. You see who is in which channel and who is talking,
read and write chat, and mute or deafen yourself, without learning any commands.

**Definition of done:** someone who has never used the CLI opens the app, types a
nickname and server, and talks and chats with a friend, with nobody explaining how.

## Scope

In:

- `yodel-client`: a new crate with the connection, roster, and voice, split out of `yodel-cli`
- `yodel-app`: a new Tauri crate that connects `yodel-client` to the UI
- `ui/`: the frontend, in Solid and plain CSS
- `yodel-audio`: detecting who is talking, and deafening

Out (deliberately):

- Images → **v4**
- Voice activation, per-user volume, device selection, invite links, certificate pinning → **v5**
- Push-to-talk. The mic is simply on or off → **later**
- Showing others that you are muted or deafened. Needs a protocol change
- Windows and macOS. Everyone testing v3 is on Linux, and voice only works there so far
- Desktop notifications, a tray icon, automatic updates
- Automatic reconnect. There is a Reconnect button

There are **no protocol changes**, so v2 servers and CLIs keep working and
nothing needs deploying.

## Decisions

| # | Question | Decision | Why |
|---|----------|----------|-----|
| D1 | What draws the UI? | HTML and CSS in the system webview, with Solid and TypeScript, built by Vite. Plain CSS, no component library | Few screens, and few dependencies |
| D2 | Solid 1 or 2? | 1.9 | 2.0 is weeks old, and the stable `vite-plugin-solid` only accepts 1.x. The cost is an upgrade later |
| D3 | What runs in Rust, and what in the webview? | Rust owns the connection, audio, and roster. The UI owns what is on screen: loaded chat, the channel being viewed, unread marks | Voice never depends on the webview, and survives it reloading |
| D4 | How do they talk? | Tauri commands one way, and a single ordered stream of events the other | One stream can't deliver a chat message before the channel it is in |
| D5 | How do the types stay in step? | `ts-rs` generates TypeScript from the Rust types. The output is committed, and CI checks it | Otherwise the fake backend in the tests could drift from the real one unnoticed |
| D6 | What does Playwright test? | The real frontend in Playwright's WebKit, with a fake backend | Playwright can't attach to Tauri's window on Linux. The cost is that the real window is checked by hand |
| D7 | Does clicking a channel move you there? | No, it shows its chat. A "Join voice chat" button moves you | v2 sends all chat to everyone for this. Browsing must not turn your mic off or make you audible elsewhere |
| D8 | What counts as talking? | Sound above a volume threshold, measured by each listener | Frames are sent the whole time the mic is on, so "frames are arriving" would light up people who are silent |
| D9 | What if audio can't start? | Connect anyway, and say that voice is unavailable | Better than an app that won't open. The CLI still refuses without `--no-audio` |
| D10 | How do friends get it? | A `.deb`, built by hand | They shouldn't need Rust and Node. The cost is that updates are manual |

## Layout

```
┌────────────────┬──────────────────────────────────────┐
│ Channels     + │ # chess            [Join voice chat] │
│                ├──────────────────────────────────────┤
│ # lobby  (you) │            Wed 31 Dec                │
│    ● tim       │ nova  21:14                          │
│    ○ nova      │ same time tomorrow?                  │
│ # chess     •  │                                      │
│    ○ max       │                                      │
├────────────────┼──────────────────────────────────────┤
│ tim  [Mic][Deaf]│ Message #chess                      │
└────────────────┴──────────────────────────────────────┘
  ● talking   • unread
```

- **Connect screen:** server and nickname, remembered in `localStorage`. Errors
  appear there in words.
- **Sidebar:** every channel, with who is in it. Talking people light up.
- **Chat:** scrolling up loads older messages and keeps your place. New messages
  scroll into view only if you were at the bottom, or wrote them yourself.
- **Composer:** Enter sends, Shift+Enter adds a line. No slash commands. Each
  channel keeps its own draft until you exit.
- **Creating a channel** shows it, but doesn't move you there, like clicking one.
- **Mic:** a button that turns it on or off. It starts off, and moving channel
  turns it off, as in v2.
- **Deafen:** silences everyone and turns the mic off. Undeafening doesn't turn
  it back on. Turning the mic on while deafened undeafens you, so that you never
  talk without hearing the answer.
- **Disconnected:** the chat stays readable, with the reason and a Reconnect button.

Every control works from the keyboard and has an accessible name, which is also
how Playwright finds it.

## Crate: `yodel-client`

`addr`, `net`, `roster`, and `voice` move here from `yodel-cli`, along with the
handshake. It prints nothing: what the CLI prints today becomes an event.

```rust
pub enum Event {
    UserJoined { user: User },
    UserLeft { user: User },
    UserMoved { user: User },
    ChannelCreated { channel: Channel },
    Chat { message: Message },
    History { channel_id: u64, messages: Vec<Message>, more: bool },
    /// The server couldn't do something we asked for.
    Error { reason: String },
    /// `user_id` is ours when it is our mic.
    Talking { user_id: u64, talking: bool },
    /// Voice won't come back until we reconnect.
    VoiceFailed { reason: String },
    /// Always the last event. Without a reason, it was an ordinary goodbye.
    Disconnected { reason: Option<String> },
}
```

- Events carry the whole user, not only an ID, so whoever shows them can name
  someone who has just left.
- Our own moves are reported when we ask for them. The server's confirmations are
  dropped, since they can be out of date by the time they arrive.
- `connect` also returns the roster as it was on joining. The events contain
  every change since, in order.
- Voice is started separately, so that each client decides what to do when it
  can't be (D9).
- Requests the server would hang up on, such as an unknown channel, fail before
  they are sent.
- `history.rs` stays in the CLI. It exists because a terminal can only append; the
  UI can insert messages anywhere.
- `sanitize` moves here, because the roster uses it. Chat in the UI keeps its
  line breaks.

## Crate: `yodel-audio`

- After decoding, the mixer measures each speaker's volume. Someone is talking
  once it passes the threshold, and stops 600 ms after it last did, so the
  indicator doesn't flicker between words. The same runs on our own mic.
- Only changes are reported, through a callback on the audio thread that must not
  block.
- `set_deafened` plays silence but keeps decoding, so indicators still work and
  there is no backlog of old speech afterwards.

## Crate: `yodel-app`

Commands: `connect`, `disconnect`, `subscribe`, `send_chat`, `join`,
`create_channel`, `get_history`, `set_mic`, `set_deafened`.

- They stay thin: check the input, then call `yodel-client`. Anything worth
  testing belongs there.
- `subscribe` first sends a snapshot (channels, users, mic, deafened, and why there
  is no voice, if there isn't), then events. That makes a reload of the webview
  safe. The first events may already be in the snapshot, so the UI must not mind
  seeing one twice. It returns whether we are connected, for the UI to ask on loading.
- Pages of history don't say which request they answer, so those asked for by an
  earlier subscriber are dropped. After a reload, the UI would take an older page
  for the newest, and never notice the gap.
- Opening and closing audio devices blocks, so it must not run on the async threads.
- Closing the window says goodbye to the server first, as Ctrl-C does in the CLI.
- Chat is untrusted. It is only ever inserted as text, a strict content security
  policy backs that up, and the webview may call only the commands above and open
  `http` and `https` links.

## Frontend: `ui/`

- One store, updated by a plain function from state and event to state, so it can
  be tested without a browser.
- Messages are kept per channel, **by ID**. That alone handles live chat
  overlapping with history. Older pages are requested before the oldest ID held.
- A failed history request gives an empty page with `more` set. Show a Retry, or
  scrolling would ask again forever.
- Unread means a message arrived in a channel you weren't viewing. It is
  forgotten on exit.

## Dependencies

| Dependency | Used by | Why |
|------------|---------|-----|
| `tauri` 2, `tauri-build` 2 | app | The window. 3 is still in alpha |
| `tauri-plugin-opener` 2 | app | Opens links in the real browser |
| `ts-rs` | app | TypeScript types (D5) |
| `solid-js` 1.9, `vite`, `vite-plugin-solid`, `typescript` | ui | D1, D2 |
| `@tauri-apps/api` 2 | ui | Calls the Rust side, and `mockIPC` for the tests |
| `@tauri-apps/cli` 2 | ui | `tauri dev`, and later the `.deb` |
| `vitest`, `@playwright/test` | ui | Tests |

Building the app needs Node (pinned in `mise.toml`) and the WebKitGTK headers.
The server and CLI must still build without either.

## Testing

- **`yodel-client`, against a real server:** the event order, joining, chat,
  history, and every way a connection ends
- **`yodel-audio`:** the talking threshold and its delay; deafening leaves no backlog
- **Vitest:** the store: overlapping history, unread marks, people moving and leaving
- **Playwright:** connecting and its errors, chatting, scrolling back without
  jumping, joining, creating, mic and deafen, disconnecting, and markup in a message showing up as text
- **By hand:** the real window, with a real server and sound

CI gains a job for the frontend, and the Rust job installs the WebKitGTK headers.

## Build order

1. `yodel-client` split out. The CLI behaves exactly as before.
2. `yodel-audio`: talking and deafening.
3. `ui/` with Vite, Solid, Vitest, Playwright, and CI: the connect screen on the
   fake backend.
4. `yodel-app`: connects to a real server and shows the channels.
5. Chat and history.
6. Channels: viewing, joining, creating, unread marks.
7. Voice: mic, deafen, and talking indicators.
8. Losing the connection, links, and keyboard use.
9. The `.deb`.
10. Docs and acceptance.

A throwaway Tauri window already drew, took typing, and ran at 60 fps on Tim's
machine. That was worth checking, because WebKitGTK has had trouble with NVIDIA
on Wayland.

## Acceptance checklist

- [ ] 🎧 Someone new gets from opening the app to talking, with no help
- [ ] 🎧 The right person lights up when they talk, and not when they are silent
- [ ] 🎧 Deafening silences everyone, and nothing old plays afterwards
- [ ] 🎧 Voice stays clean while scrolling through a long history, and through a reload
- [ ] The app and the CLI share a v2 server without trouble
- [ ] Closing the window shows others that you left at once
- [ ] Stopping the server shows why, and Reconnect works
- [ ] The `.deb` installs and runs on a machine without Rust or Node
- [ ] The server and CLI build without Node or WebKitGTK
- [ ] All tests pass without a sound card or display; clippy is clean

## Known v3 debts (intentional)

- Nothing automated covers the real window (D6)
- No push-to-talk. A key that works while another window is focused needs a
  desktop portal on Wayland, which Tauri's shortcut plugin doesn't support yet
- Nobody sees that you are muted or deafened → **the next protocol change**
- Reconnecting is manual, and unread marks are lost on exit → **v5**, if it annoys us
