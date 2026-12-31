# Yodel

A tiny, self-hostable voice + chat server for a handful of friends. One binary,
one UDP port, no accounts. See [DESIGN.md](DESIGN.md) for the plan.

**Status: v0.** Text chat in a single channel, from the terminal. No voice yet.

> **v0 is not secure.** Anyone who can reach the server can join, and clients
> don't verify the server's identity. Traffic is encrypted, but an active
> attacker could impersonate the server.

## Build

Needs Rust (the version is pinned in `mise.toml`) and a C compiler.

```
cargo build --release
```

This produces `target/release/yodel-server` and `target/release/yodel-cli`.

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

## Develop

```
cargo test --workspace    # some tests wait out real timeouts, up to 15s
cargo clippy --workspace --all-targets
cargo fmt
```

- `crates/yodel-proto`: message types and framing, shared by both sides
- `crates/yodel-server`: the server
- `crates/yodel-cli`: the terminal client
