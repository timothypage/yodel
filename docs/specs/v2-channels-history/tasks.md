# Yodel v2 Tasks

Goal: several channels, and chat that survives a restart. Spec: [design.md](./design.md).

Tasks run in order; each ends in something you can check and is roughly one
commit. Everything keeps working after each one.

🎧 marks checks that need a person with headphones.

## 1. Storage

A module in `yodel-server` with no networking. Nothing uses it yet.

- [x] Add `rusqlite` (`bundled`) and `tempfile` to `[workspace.dependencies]`
- [x] Open `yodel.db` in a data directory, creating the directory with mode `0700`
- [x] Settings: WAL, `synchronous = NORMAL`, `foreign_keys = ON`, `locking_mode = EXCLUSIVE`
- [x] Schema version 1 through `user_version`, created in a transaction, with `lobby` as channel 1
- [x] Refuse a newer schema, and a database another server has open, with readable errors
- [x] Load channels and the highest message ID; insert a message; insert a channel
- [x] History page: newest first in SQL, returned oldest first, with `more`; stops at the limit or 48 KiB
- [x] Storage thread: bounded queue, `oneshot` answers, and a shutdown that finishes the queue
- [x] Tests: reopening keeps everything; duplicate names; paging returns every message once, including 16 KiB ones; both refusals; shutdown saves everything queued

An exclusive lock is only taken on first access, so touch the database while
opening it, or a second server would fail later instead of at startup.

**Done when:** `cargo test -p yodel-server` passes.

## 2. Protocol version 2

- [ ] Messages and types as in the design; `Hello` and `Rejected` keep their positions and fields
- [ ] `validate_channel_name`, returning the lowercased name
- [ ] Bump `PROTO_VERSION` to 2, and note it in the doc comment
- [ ] Adapt the server and CLI: everyone is in `lobby`, and `Chat` carries a `Message`
- [ ] Until tasks 3 and 4, the server answers new requests with `Error`
- [ ] Tests: round trips; channel name rules; the exact bytes of `Hello` and `Rejected`, so they can't change by accident; a full history page fits in a frame

Lowercasing can make a name longer, so check its length afterwards.

**Done when:** all tests pass, chat and voice work as in v1, and a client
claiming version 1 is rejected readably.

## 3. Saved chat

- [ ] `--data-dir`, defaulting to `./yodel-data`; log the full path; add `/yodel-data/` to `.gitignore`
- [ ] `Server::bind` takes the data directory; tests use temporary ones
- [ ] `chat`: under the lock, reserve a queue place, assign the ID, queue the save, broadcast
- [ ] Full queue: `Error` to the author, and nothing is sent
- [ ] Failed save: log an error and carry on
- [ ] `GetHistory`: the read loop waits for the page, then queues it for that client
- [ ] Shutdown finishes the queue, waiting up to 5 seconds
- [ ] Tests: history survives a restart and IDs keep increasing; history includes a message sent just before the request; an unknown channel disconnects only its sender

**Done when:** tests pass, and `kill -9` while chatting leaves a database that
opens with at most the last moments missing.

## 4. Channels on the server

- [ ] Channels in `ServerState`, loaded at startup and sent in `Welcome`
- [ ] `CreateChannel`: save, then register and broadcast, in a task of its own
- [ ] `Error` for a taken or invalid name, and for more than 100 channels
- [ ] `Join`: update the session and broadcast `UserMoved` under one lock; do nothing if already there
- [ ] Voice goes only to others in the speaker's channel
- [ ] Tests: voice follows people as they move; chat reaches every channel; two clients creating one name at once give one channel and one `Error`; channels survive a restart

Count channels still being created towards the 100, or simultaneous requests
could pass the limit.

**Done when:** `cargo test -p yodel-server` passes.

## 5. Channels in the CLI

- [ ] Parse input into a command, chat, mic toggle, or error, in a function with no I/O
- [ ] `/channels`, `/join`, `/create`, `/help`, and `//text`
- [ ] Unknown commands and channels print an error and send nothing
- [ ] `/join` switches channel when sent, not when confirmed
- [ ] Turn the mic off before sending `Join`, and say so if it was on
- [ ] `Voice::present` holds only people in our channel; `remove_speaker` when they leave it, or when we do
- [ ] Show chat only from our channel; print moves, new channels, and `Error`
- [ ] Tests: parsing; `/join` followed at once by chat sends it to the new channel

The input and receiving tasks now both need the current channel and the channel
list. Share one small struct behind a mutex, as `Voice` does, not the whole
`Screen`.

**Done when:** tests pass, and 🎧 people in different channels don't hear each
other.

## 6. History in the CLI

- [ ] Ask for 20 messages on connecting and on every move
- [ ] Hold live messages while waiting, then print those newer than the page
- [ ] Ignore history for a channel we have left
- [ ] `/history` prints the 20 messages before the oldest shown, or says there are no more
- [ ] Day lines whenever the date changes
- [ ] Tests: overlap prints once and in order; leaving and returning before the first answer arrives; day lines follow the local time zone

Leaving and coming back quickly means two answers for the same channel. Answers
arrive in request order, so count the ones still due and use only the last.

**Done when:** after a server restart, a reconnecting client sees the earlier chat.

## 7. Docs and deployment

- [ ] README: channels, commands, `--data-dir`, backups, and that history is readable by anyone who can connect
- [ ] DESIGN.md: anything that turned out differently
- [ ] VPS: `StateDirectory=yodel` and `--data-dir /var/lib/yodel` in the unit; deploy; update `notes/server.md`

**Done when:** the VPS keeps its history across a redeploy.

## 8. Acceptance

- [ ] All tests pass without a sound card; clippy and `cargo fmt --check` are clean
- [ ] The server starts with no config and creates its data directory
- [ ] `/history` reaches the first message ever sent, with none missing or repeated
- [ ] A v1 client gets a readable `Rejected`
- [ ] 🎧 Two conversations in two channels don't hear each other
- [ ] 🎧 Moving with the mic on turns it off
- [ ] 🎧 Voice stays clean while another client pages through a long history

## Not in v2

Nested channels, renaming or deleting channels, images, accounts, private
channels, search, unread tracking, reconnect, any UI beyond the CLI. See the
design for where each lands.
