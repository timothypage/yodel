# v2 Spec — "rooms that remember"

## Goal

The server has several channels instead of one lobby. You talk and listen in
the channel you are in, and chat is still there after a restart.

**Definition of done:** two people hold separate conversations in separate
channels, the server restarts, and everyone who reconnects can read what was said.

## Scope

In:

- `yodel-server`: channels, moving between channels, SQLite storage
- `yodel-proto`: channel, move, and history messages
- `yodel-cli`: commands to list, create, and join channels, and to read history

Out (deliberately):

- Any UI beyond the line-based CLI → **v3**
- Splitting a `yodel-client` crate out of `yodel-cli`. It should be v3's first step
- Nested channels. A handful of friends won't have enough channels to need grouping
- Renaming or deleting channels, and editing or deleting messages. Without
  identities we can't say who may do it → **v5**
- User accounts and private channels → **v5**
- Images → **v4**
- Search, retention limits, unread tracking
- Automatic reconnect

## Decisions

| # | Question | Decision | Why |
|---|----------|----------|-----|
| D1 | Do voice and text share a "current channel"? | Only voice has one. Chat names its channel, and every client receives all chat | v3 can show unread channels, or read one while talking in another, with no protocol change. It costs little at ~5 users |
| D2 | Who can create channels? | Anyone | There are no identities to check. Capped at 100 channels |
| D3 | What does history record as the author? | The nickname, as text | Session IDs mean nothing after a restart. The cost is that nicknames prove nothing: anyone can post as an absent "tim" |
| D4 | Where does SQLite run? | On one dedicated thread, fed by a queue | A slow disk must not hold the state lock, because voice needs that lock every 20 ms |
| D5 | Is chat saved before it is sent out? | No, it is sent and queued for saving together | Chat never waits for the disk. A crash can lose the last moments |
| D6 | How do clients get history? | They ask for a page at a time, by channel | Keeps `Welcome` small, and scrolling back uses the same request |
| D7 | Does the mic stay on when you change channel? | No | You should never talk to a new audience by accident |
| D8 | Where is data kept? | `./yodel-data`, or `--data-dir` | Still no setup, and easy to find and back up |

## Channels

- Channels are a flat list. Each holds both people and chat; there are no separate
  "voice" and "text" kinds.
- Channel 1 is `lobby`, created with the database. Everyone starts there.
- Names are 1–32 characters, with no whitespace, control characters, or `#`.
  The server lowercases them, and they are unique.
- Names are for people. The protocol uses IDs.
- Channels are never removed in v2, so an ID the client has seen stays valid.

## Crate: `yodel-proto`

`PROTO_VERSION` becomes `2`. ALPN stays `yodel/0`.

```rust
pub enum ClientMsg {
    Hello { proto_version: u16, nickname: String },       // unchanged
    Chat { channel_id: u64, text: String },               // any channel
    Join { channel_id: u64 },
    CreateChannel { name: String },
    /// Newest messages with an ID below `before`, or the newest of all.
    GetHistory { channel_id: u64, before: Option<u64>, limit: u16 },
}

pub enum ServerMsg {
    Welcome { user_id: u64, users: Vec<User>, channels: Vec<Channel> },
    Rejected { reason: String },                          // unchanged
    Chat { message: Message },
    UserJoined { user: User },
    UserLeft { user_id: u64 },
    /// Sent to everyone, including the user who moved.
    UserMoved { user_id: u64, channel_id: u64 },
    ChannelCreated { channel: Channel },
    /// Oldest first. `more` means there are older messages than these.
    History { channel_id: u64, messages: Vec<Message>, more: bool },
    /// A request failed, but the session goes on. Shown to the user.
    Error { reason: String },
}

pub struct User { pub id: u64, pub nickname: String, pub channel_id: u64 }

pub struct Channel { pub id: u64, pub name: String }

pub struct Message {
    pub id: u64,
    pub channel_id: u64,
    pub author: String,
    pub text: String,
    pub ts_unix_ms: u64,
}
```

- **`Hello` and `Rejected` must keep their positions and fields.** postcard
  identifies variants by position, and a v1 client has to be able to read its
  `Rejected`.
- Message IDs increase across the whole server. They give the order, and let
  clients spot duplicates; timestamps don't, since the clock can jump.
- `Chat` loses `from`. Live and stored messages have the same shape.
- A history page has at most 100 messages, and stops early at 48 KiB of encoded
  messages so that it fits in a 64 KiB frame. One message always fits, so paging
  always makes progress.
- `validate_channel_name` sits beside `validate_nickname` and returns the
  lowercased name.
- Voice datagrams don't change.

## Crate: `yodel-server`

```
yodel-server [--listen 0.0.0.0:5316] [--data-dir ./yodel-data]
```

### Database

`rusqlite` with its `bundled` feature, so there is no system SQLite to install.
It needs a C compiler, which `aws-lc-rs` already does.

```sql
CREATE TABLE channels (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE messages (
    id         INTEGER PRIMARY KEY,
    channel_id INTEGER NOT NULL REFERENCES channels(id),
    author     TEXT NOT NULL,
    text       TEXT NOT NULL,
    ts_unix_ms INTEGER NOT NULL
);
CREATE INDEX messages_by_channel ON messages (channel_id, id);

INSERT INTO channels (id, name) VALUES (1, 'lobby');
```

- The file is `yodel.db` in the data directory, which is created with mode
  `0700`. Log its full path at startup.
- `PRAGMA user_version` holds the schema version. Older databases are migrated
  in a transaction; newer ones are refused with a readable error.
- Settings: WAL, `synchronous = NORMAL`, `foreign_keys = ON`, and
  `locking_mode = EXCLUSIVE`. The last makes a second server on the same data
  fail at startup, which matters because message IDs are assigned in memory.
- If the database can't be opened, the server doesn't start.

### Storage thread

A plain thread owns the connection and works through a bounded queue in order.
Requests that need an answer carry a `oneshot` sender.

**That single queue is what makes history consistent:** a history request is
handled after every message queued before it.

- **Chat:** under the state lock, take the next message ID, reserve a place in
  the queue, queue the save, and broadcast. The next ID is loaded at startup. A full
  queue means the disk is badly behind: the author gets `Error` and the message
  isn't sent.
- **Failed save** (such as a full disk): log an error and carry on. Live chat
  matters more, but the message will be missing from history.
- **Create channel:** the one change that waits for the disk. Save it, then add
  it to the in-memory state and broadcast `ChannelCreated`, so no message can
  refer to an unsaved channel. This runs in its own task: if the creator
  disconnects midway, the channel must not exist only on disk. The unique constraint
  settles two people creating the same name at once.
- **History:** the session's read loop waits for the answer, then queues it for
  the client. So each client has at most one history request running. If reading
  fails, the client gets `Error` and then an empty page with `more` set, so that
  every request still has exactly one answer and can be retried.
- **Shutdown:** after disconnecting everyone, finish the queue and close the
  database, waiting up to 5 seconds.

### State and voice

- `ServerState` keeps the channels in memory, and each session its `channel_id`.
- `Join` updates it and broadcasts `UserMoved` under one lock. Joining the
  channel you are already in does nothing.
- Voice goes to everyone else **in the speaker's channel**.
- An unknown channel ID is a protocol error and disconnects the client.
- A taken or invalid name, or too many channels, is an `Error`.

## Crate: `yodel-cli`

| Input | Effect |
|-------|--------|
| `/channels` | List the channels, with who is in each |
| `/join chess` | Move there and show its last 20 messages |
| `/create chess` | Create a channel. Doesn't move you |
| `/history` | Show the 20 messages before the oldest one shown |
| `/help` | List the commands |
| `//text` | Send `/text` as chat |
| empty line | Toggle the mic, as before |

Any other line starting with `/` is an error and isn't sent, so a typo can't end
up in chat.

```
* you are in #lobby
--- Tue 30 Dec ---
[21:14:02] nova: same time tomorrow?
--- Wed 31 Dec ---
[14:02:11] tim: here
* nova moved to #chess
```

- The CLI shows chat only from the channel you are in, and asks for history on
  connecting and on every move.
- A day line is printed whenever the date changes.
- **Chat can arrive between asking for history and getting it.** Hold live
  messages for that channel until the history is printed, then print those with a
  higher ID than its last. Ignore history for a channel we have since left.
- On `/join`, switch channels when sending the request, not when it is confirmed.
  Otherwise, a line typed right after it would go to the old channel.
- Turn the mic off before sending `Join`, and print `* mic off` if it was on. Its
  last 20 ms may still reach the new channel.
- `Voice::present` becomes "who is in my channel". On `UserMoved` out of it, or
  when we move ourselves, call `remove_speaker`. This also drops late datagrams
  from the old channel.

## Dependencies

| Crate | Used by | Why |
|-------|---------|-----|
| `rusqlite` 0.44 (`bundled`) | server | Storage |
| `tempfile` 3 | server and CLI tests | Throwaway data directories |

## Testing

**Storage, no network:**

- A new database has a lobby; reopening one keeps its channels and messages
- A newer schema version, and a second server on the same data, are refused
- Paging backwards returns every message exactly once, including with 16 KiB messages
- Duplicate names are refused, including ones that differ only in case

**Server:**

- Voice reaches only the speaker's channel, and follows people when they move
- Chat reaches everyone, whatever channel they are in
- History includes a message sent just before the request
- Chat and channels survive a restart, and message IDs keep increasing
- A name conflict gives `Error` and the session continues; an unknown channel ID
  disconnects only its sender
- A v1 client gets a readable `Rejected`

**CLI:**

- Parsing of every command, `//`, and unknown commands
- Live messages that overlap with history are printed once and in order
- `/join` followed at once by a line of chat sends it to the new channel

**By ear:** two pairs in two channels don't hear each other, and moving with the
mic on turns it off.

## Build order (suggested commits)

1. `yodel-server` storage: schema, migrations, paging, and the thread. Not used yet.
2. `yodel-proto`: new messages, `validate_channel_name`, version 2. Server and CLI
   adapted, still with only the lobby.
3. Server: save chat and answer `GetHistory`; `--data-dir`; clean shutdown.
4. Server: create and join channels; voice by channel.
5. CLI: commands and the channel list.
6. CLI: history, day lines, and merging with live chat.
7. README, DESIGN.md, and the server's systemd unit.

## Deploying

The sandboxed service on the VPS can't write anywhere yet. Its unit needs
`StateDirectory=yodel` and `--data-dir /var/lib/yodel`, and
`StateDirectoryMode=0700`, since the default lets every local user read it. v1
clients are refused once the server is updated, so update both together.

To back up, stop the server and copy the data directory.

## Acceptance checklist

- [ ] The server starts with no config and creates its data directory
- [ ] Chat and channels survive a restart
- [ ] `kill -9` while chatting leaves a database that opens, missing at most the last moments
- [ ] Two conversations in two channels don't hear each other
- [ ] Moving with the mic on turns it off
- [ ] `/history` reaches the first message ever sent, with none missing or repeated
- [ ] Voice stays clean while another client pages through a long history
- [ ] A v1 client gets a readable `Rejected`
- [x] The VPS runs v2 and keeps its history across a redeploy
- [ ] All tests pass without a sound card; clippy is clean

## Known v2 debts (intentional)

- Anyone who can connect can read all history and create channels → **v5** identities and invites
- Authors in history are unverified nicknames → **v5**
- Channels can't be renamed or deleted, so typos stay → **v5**, or sooner if it annoys us
- History grows forever → **if a database ever gets big**
- Every client receives all chat → **if we outgrow ~5 users**
