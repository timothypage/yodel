# Yodel

A tiny, self-hostable voice + chat server for a handful of friends. One binary,
one UDP port, no accounts. See [DESIGN.md](DESIGN.md) for the plan.

**Status: v1.** Voice and text chat in a single channel, from the terminal. The
client's voice support is Linux only.

> **Yodel is not secure yet.** Anyone who can reach the server can join, and clients
> don't verify the server's identity. Traffic is encrypted, but an active
> attacker could impersonate the server.

## Build

Needs Rust (the version is pinned in `mise.toml`) and a C compiler. The client
also needs CMake, pkg-config, and the ALSA headers. On Ubuntu:

```
sudo apt install cmake libasound2-dev pkg-config
```

```
cargo build --release
```

This produces `target/release/yodel-server` and `target/release/yodel-cli`. For
just the server, which needs none of those packages, add `-p yodel-server`.

## Run a server

```
yodel-server
```

It listens on UDP port 5316 on all IPv4 addresses. There is nothing to configure
and nothing is saved: chat history is gone when the server stops.

- Friends outside your network need UDP port 5316 forwarded to this machine.
- Use another address or port with `--listen 0.0.0.0:9999`.
- For more detailed logs, set `RUST_LOG=yodel_server=debug`.

## Connect

```
yodel-cli --nick tim example.com
```

Add a port if it isn't the default: `example.com:9999`. Type to chat, and press
Ctrl-C or Ctrl-D to leave. If your nickname is taken you get a numbered one, such
as `tim-2`.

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
- `crates/yodel-cli`: the terminal client
