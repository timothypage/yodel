# Yodel

A tiny, self-hostable voice + chat server for a handful of friends. One binary,
one UDP port, no accounts. See [DESIGN.md](DESIGN.md) for the plan,
and [how we work](docs/how-we-work.md) for how each version gets built.

**Status: v2.** Voice and text chat in several channels, with saved history, from
the terminal. The client's voice support is Linux only.

> **Yodel is not secure yet.** Anyone who can reach the server can join, **read
> everything ever said there**, and use any nickname that isn't taken at the
> moment. Clients don't verify the server's identity: traffic is encrypted, but
> an active attacker could impersonate the server.

## Build

Needs Rust (the version is pinned in `mise.toml`) and a C compiler. The client
also needs CMake, pkg-config, and the ALSA headers. On Ubuntu:

```
sudo apt install cmake libasound2-dev pkg-config
```

```
cargo build --release -p yodel-server -p yodel-cli
```

This produces `target/release/yodel-server` and `target/release/yodel-cli`. The
server alone needs none of those packages.

The desktop app is still being built. It also needs Node (the version is pinned
in `mise.toml`) and the WebKitGTK headers. Building or testing the whole workspace
needs the headers too, but not Node.

```
sudo apt install libwebkit2gtk-4.1-dev
cd ui
npm ci
npm run app
```

## Run a server

```
yodel-server
```

It listens on UDP port 5316 on all IPv4 addresses, and there is nothing to
configure. Channels and chat are saved in `yodel-data` in the current directory;
the log shows the full path.

- Friends outside your network need UDP port 5316 forwarded to this machine.
- Use another address or port with `--listen 0.0.0.0:9999`.
- Keep the data somewhere else with `--data-dir /var/lib/yodel`.
- For more detailed logs, set `RUST_LOG=yodel_server=debug`.
- Update the server and clients together. A client with another protocol version
  is refused, and told why.

To back up, stop the server and copy the whole data directory. Messages can't be
deleted and history has no size limit. To start afresh, stop the server and
delete the directory.

## Connect

```
yodel-cli --nick tim example.com
```

Add a port if it isn't the default: `example.com:9999`. Type to chat, and press
Ctrl-C or Ctrl-D to leave. If your nickname is taken you get a numbered one, such
as `tim-2`.

### Channels

Everyone starts in `#lobby`. You talk, listen, and chat in the channel you are
in. On arriving you see its last 20 messages.

| Type | To |
|------|----|
| `/channels` | list the channels, and who is in each |
| `/join chess` | move to a channel; this turns your mic off |
| `/create chess` | create a channel, without moving to it |
| `/history` | show the 20 messages before the oldest one shown |
| `/help` | list the commands |
| `//text` | send `/text` as chat |

Anyone can create a channel, but for now they can't be renamed or deleted.

### Talking

**Wear headphones.** There is no echo cancellation, so with speakers everyone
hears themselves back.

The mic starts off. Press Enter on an empty line to turn it on, and again to turn
it off. Your desktop may show the mic as in use the whole time, but nothing is
sent while it is off.

- Yodel uses the default microphone and speakers, which must support 48 kHz.
  Choose others in your desktop's sound settings.
- `--no-audio` gives you text chat only, for machines without a sound card.
- `--voice-stats` prints how well each speaker is being received, every 5 seconds.

## Develop

```
cargo test --workspace    # some tests wait out real timeouts, up to 15s
cargo clippy --workspace --all-targets
cargo fmt
```

The tests don't need a sound card. To hear yourself through everything but the
network, run `cargo run -p yodel-audio --example loopback`.

- `crates/yodel-proto`: message types and framing, shared by both sides
- `crates/yodel-audio`: microphone, speakers, Opus, and jitter buffer, with no networking
- `crates/yodel-server`: the server
- `crates/yodel-client`: everything a client does apart from showing it
- `crates/yodel-cli`: the terminal client
- `crates/yodel-app`: the desktop app, which connects `yodel-client` to the UI
- `ui`: the app's UI. `npm run check`, `npm test`, and `npm run test:e2e` test it
  without the rest. The last needs `npx playwright install --with-deps webkit` once
