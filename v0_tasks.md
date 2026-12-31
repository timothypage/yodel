# Yodel v0 Tasks

Goal: two terminals chatting over QUIC. Spec: [DESIGN.md](./DESIGN.md), "v0 Spec".

Tasks run in order; each ends in something you can check and is roughly one commit.

## Decisions

DESIGN.md was ambiguous or incomplete on these. It now reflects the answers below.

| # | Question | Decision |
|---|----------|----------|
| D1 | `yodel-proto` "contains no I/O", but the framing API takes quinn streams, and the tests want an in-memory buffer | Make framing generic over `AsyncRead`/`AsyncWrite`. Proto depends on tokio's `io-util`, not quinn |
| D2 | Nickname taken: the `Rejected` comment says reject, the notes say append `-2` | Append a suffix; reject only invalid names. The result must still fit in 32 chars |
| D3 | Does the sender receive their own `Chat` back? | Yes. Everyone sees the same order and server timestamps |
| D4 | QUIC drops idle connections, so a quiet user would be disconnected | Client sends keep-alives every 5s; idle timeout is 15s |
| D5 | If ALPN changes with the protocol version, a mismatch fails in TLS and never reaches `Rejected` | Keep ALPN at `yodel/0` for all of v0; `PROTO_VERSION` does the version check |
| D6 | How does a client learn its final nickname after a suffix is added? | `Welcome.users` includes the new user; look it up by `user_id` |

## 0. Setup

- [x] Pin Rust for this project: `mise use rust@1.95.0`
- [x] `git init`, `.gitignore` with `/target`, commit DESIGN.md and this file
- [x] Update DESIGN.md with the decisions above

## 1. Workspace scaffolding

- [x] Root `Cargo.toml` with `resolver = "3"`, edition 2024, and shared `[workspace.dependencies]`
- [x] Create `yodel-proto` (lib), `yodel-server` (lib + thin bin), `yodel-cli` (bin)
- [x] Commit `Cargo.lock`

The server is a lib + bin so integration tests can start it in-process on port 0.

**Done when:** `cargo build`, `cargo clippy --workspace`, and `cargo fmt --check` pass.

## 2. `yodel-proto`: messages and framing

- [x] `ClientMsg`, `ServerMsg`, `User`; derive `Debug`, `Clone`, `PartialEq` as well as serde
- [x] Constants: `PROTO_VERSION`, `ALPN`, `DEFAULT_PORT` (5316), `MAX_FRAME_SIZE` (64 KiB)
- [x] `write_msg`: u32 LE length + postcard body; refuse oversized messages
- [x] `read_msg`: check the length *before* allocating; `Ok(None)` only on EOF at a frame boundary; EOF mid-frame is an error
- [x] Nickname validation helper (trim, 1–32 chars, no control characters)
- [x] Tests: round-trip every variant, several frames back to back, clean EOF, truncated frame, oversized length, garbage body, nickname rules

Keep `Hello` as the first variant with `proto_version` as its first field, so
later versions can still decode enough to reject each other.

**Done when:** `cargo test -p yodel-proto` passes.

## 3. `yodel-server`: listen and handshake

- [x] `clap` args: `--listen`, default `0.0.0.0:5316`
- [x] `tracing-subscriber` with an env filter, default `info`
- [x] In-memory self-signed cert via `rcgen`; quinn config with ALPN and idle timeout
- [x] Accept loop: one task per connection; a failed connection is logged and never stops the loop
- [x] Accept the control stream and read `Hello`, with a timeout (~5s) so silent clients don't linger
- [x] Check version and nickname; reply `Welcome` or `Rejected`
- [x] After `Rejected`, finish the stream and wait for delivery before closing, or the client may never see the reason
- [x] `ServerState` and `SessionHandle`; register the session and log the join

**Done when:** the server starts with no config, and a test client on loopback gets `Welcome`.

## 4. `yodel-cli`: connect and handshake

- [x] `clap` args: `--nick`, `<host[:port]>`; handle IPv4, IPv6, and DNS names
- [x] Custom rustls verifier that skips checks, marked `// v0 ONLY, replaced by TOFU pinning in v5`
- [x] Client transport config: ALPN, keep-alive (D4)
- [x] Open the bidirectional stream, send `Hello`, print the roster or rejection reason
- [x] Clear error when the server is unreachable
- [x] Server: broadcast `UserJoined` to everyone else; client prints `* nova joined`

Register the session, snapshot the roster, and queue `UserJoined` under one lock
hold. Otherwise simultaneous joiners can miss each other. `Welcome` must also be
the first message the new client receives.

**Done when:** client A sees client B join.

## 5. Chat end to end

- [x] Server: split each session into a read loop and a write loop fed by a bounded `mpsc` (256)
- [x] Server: on `Chat`, stamp the time and `try_send` to every session; never `.await` while holding the lock
- [x] Server: a full queue means the client is too slow, so disconnect it
- [x] Server: ignore empty messages; a second `Hello` is a protocol error
- [x] Client: stdin lines → `Chat`; keep an `id → nickname` map from the roster and joins/leaves
- [x] Client: print `[14:02:11] tim: hello` in local time; strip control characters so peers can't send terminal escapes
- [x] Integration test: two clients exchange messages and see the same order

`read_msg` is not cancellation-safe: used directly in a `tokio::select!` loop it
can lose half a frame. Give reads their own task. Local time also needs a crate
not in the DESIGN.md list (`jiff` or `chrono`).

**Done when:** two terminals can hold a conversation.

## 6. Disconnects

- [x] One cleanup path for every exit (clean close, error, timeout, slow client): remove the session, then broadcast `UserLeft` exactly once
- [x] Client: Ctrl-C and Ctrl-D close the connection and flush the close with `endpoint.wait_idle()`
- [x] Client: exit promptly on Ctrl-C (tokio's stdin read blocks a thread and can hang runtime shutdown)
- [x] Client: print a message and exit when the server goes away
- [x] Server: Ctrl-C closes all connections and exits
- [x] Integration tests: clean leave, abrupt drop, and the server still accepting clients afterwards

**Done when:** SIGKILL on a client produces `UserLeft` for others within the idle timeout.

## 7. Edge cases

- [x] Nickname collisions: `tim`, `tim-2`, `tim-3`; truncate the base so the result fits 32 chars
- [x] Test: wrong `PROTO_VERSION` gets a readable `Rejected`
- [x] Test: an oversized or garbage frame drops only that client
- [x] Client: over-long input shows an error instead of disconnecting
- [x] Cap chat text below the frame limit, since `ServerMsg::Chat` adds fields and a maximum-size incoming message might not fit when rebroadcast

**Done when:** all of the above are covered by tests.

## 8. Acceptance

- [x] `cargo run -p yodel-server` starts with no config
- [x] Two `yodel-cli` instances chat with each other
- [x] Client A sees B join and leave
- [x] SIGKILLed client is removed within the idle timeout and others see `UserLeft`
- [x] Two clients sit idle for several minutes and stay connected
- [x] Mismatched `PROTO_VERSION` gets a readable `Rejected`
- [x] All tests pass; clippy is clean
- [ ] Demo across two real machines, ideally over the internet with the UDP port forwarded
- [x] Short README: build, run, connect

## Not in v0

Voice, persistence, multiple channels, identities, invite tokens, cert
verification, reconnect, rate limiting, TUI. See DESIGN.md for where each lands.
