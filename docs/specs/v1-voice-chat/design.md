# v1 Spec — "two terminals talking, out loud"

## Goal

Everyone in the lobby can talk to each other from `yodel-cli`. Press Enter on
an empty line to turn the mic on, and again to turn it off. Text chat keeps
working as before.

**Definition of done:** a conversation between two people on different
networks that both would call comfortable.

## Scope

In:

- New `yodel-audio` crate: capture, Opus, jitter buffer, mixing, playback
- `yodel-proto`: voice datagram types
- `yodel-server`: relay voice datagrams to everyone else, without decoding them
- `yodel-cli`: mic toggle, `--no-audio`, `--voice-stats`

Out (deliberately):

- Hold-to-talk and a TUI. The TUI comes soon as its own piece of work
- macOS and Windows
- Echo cancellation, noise suppression, gain control. **We assume headphones**
- Resampling. Devices must accept 48 kHz
- Choosing devices. We use the system defaults; pick others in desktop settings
- Adaptive jitter buffering and Opus forward error correction (FEC)
- Voice activity detection, mute/deafen, per-user volume

## Decisions

| # | Question | Decision | Why |
|---|----------|----------|-----|
| D1 | How does push-to-talk work in a terminal? | Enter on an empty line toggles the mic | Works in every terminal and keeps line-based input. The cost is that a mic can be left on by accident |
| D2 | Where does audio code live? | A new `yodel-audio` crate with no networking | The server never links audio libraries, and the TUI and Tauri clients can reuse it |
| D3 | Which Opus? | The `opus` crate, which builds libopus | It is the reference codec. The cost is needing CMake to build |
| D4 | Which jitter buffer? | Handwritten, with a fixed 60 ms target | Easy to understand and test. Adaptive buffering would lower delay on good networks |
| D5 | How are lost packets hidden? | Opus packet loss concealment only | FEC can be added later without changing the wire format |
| D6 | How do we handle clock drift between sound cards? | Skip or conceal single frames | A rare small glitch is much simpler than continuous resampling |
| D7 | Who says who is speaking? | The server adds the speaker's ID | A client can't speak as someone else |

## Pipeline

```
speaker's client                       server          listener's client

mic callback                                           speaker callback
   ↓ ring buffer                                          ↑ ring buffer
audio thread                                           audio thread
   20 ms frames → Opus encode                             mix all speakers
   ↓ channel                                              ↑ Opus decode
network task ──── datagram ────► add ID, ─ datagram ─►    ↑ jitter buffer
                                 relay                    ↑ channel
                                                       network task
```

Every client runs both halves on a single audio thread.

**Rule for the audio callbacks:** they only copy samples to or from a ring
buffer. No locks, allocation, logging, or I/O. A late callback is an audible
click.

### Delay budget

| Stage | Approx. |
|-------|---------|
| Capture buffer | 10 ms |
| Filling one frame | 20 ms |
| Jitter buffer | 60 ms |
| Playback ring buffer | 20–40 ms |
| Output buffer | 10 ms |
| **Total, before network transit** | **120–140 ms** |

These are estimates, not measurements.

## Crate: `yodel-proto`

Each voice datagram is one postcard-encoded struct. A datagram already has
boundaries, so there is no length prefix.

```rust
/// client → server
pub struct VoiceFrame<'a> {
    pub seq: u32,
    /// Last frame before the mic went off.
    pub end: bool,
    pub opus: &'a [u8],
}

/// server → client
pub struct RelayedVoice<'a> {
    pub from: u64,
    pub frame: VoiceFrame<'a>,
}

pub const MAX_OPUS_BYTES: usize = 500;
```

- `seq` goes up by one per frame *sent*, for the whole session. It does not
  advance while the mic is off or reset when it comes back on.
- `MAX_OPUS_BYTES` keeps a datagram well inside one QUIC packet. Normal frames
  are about 80 bytes.
- `PROTO_VERSION` becomes `1`: a v0 client could join but would silently never
  hear anyone.
- ALPN stays `yodel/0`, so old clients still get a readable `Rejected`. Its doc
  comment needs updating to say so.
- Control messages don't change.

## Crate: `yodel-server`

- Add a third loop to each session, beside the read and write loops:
  `read_datagram` → decode → check size → add `from` → `send_datagram` to every
  other session. It starts once the user has joined.
- `send_datagram` never waits, so it is safe to call under the state lock.
- Ignore failed sends. Voice is disposable, and a dead connection is already
  cleaned up by its own session.
- A malformed or oversized datagram is a protocol error and disconnects that
  client, just like a bad control frame.
- Voice is never sent back to its speaker.

**Set `datagram_send_buffer_size` to 4 KiB, on both server and client.** Quinn
discards the oldest datagrams only when this buffer is full. The default is
large enough to hold minutes of speech, so a congested listener would fall
further and further behind. At 4 KiB the backlog is under a second with one
speaker.

## Crate: `yodel-audio`

No networking and no async: Opus frames go in and out, and the caller moves them.

```rust
pub struct EncodedFrame { pub seq: u32, pub end: bool, pub opus: Vec<u8> }

impl AudioEngine {
    /// Opens the default devices and starts the audio thread.
    /// `on_frame` runs on that thread and must not block. `on_error` is called
    /// at most once, if a device fails later on.
    pub fn start(
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        on_error: impl FnOnce(anyhow::Error) + Send + 'static,
    ) -> Result<Self>;
    pub fn set_transmitting(&self, on: bool);
    pub fn receive(&self, from: u64, frame: EncodedFrame);
    pub fn remove_speaker(&self, from: u64);
    pub fn stats(&self) -> Vec<SpeakerStats>;
    /// Overruns and underruns on this machine.
    pub fn counters(&self) -> &Counters;
}
```

### Devices

- `cpal`, using its default ALSA host. PipeWire handles that transparently.
- 48 kHz, mono, `f32`, `BufferSize::Fixed(480)` (10 ms) in both directions.
- If a device refuses, fail with an error that names the device and settings.
- If a device fails mid-session, report it and keep text chat running.
  Restarting the client recovers voice.
- Errors from `cpal` aren't enough to notice this: when PipeWire drops a stream,
  the callbacks just stop. A device with no callback for 5 s counts as failed.

Tried on the dev machine (Ubuntu 24.04, PipeWire 1.0.5): this configuration
opens, delivers exactly 480 samples per callback, and works in two processes at
once. So two clients can be tested on one machine. The default buffer size
there is 1024 samples.

### Sending

- Opus: `Voip` mode, 32 kbps, mono, 20 ms (960 samples), FEC and DTX off. Set
  the bitrate explicitly, because the default is much higher.
- The mic stream stays open for the whole session, so the first word isn't cut
  off. While the mic is off, samples are read and thrown away. A side effect is
  that the desktop's "mic in use" indicator stays lit.
- Turning the mic off sends one more frame, with `end: true`.
- Reset the encoder each time the mic comes on.

### Jitter buffer

One per speaker. It is a plain data structure with no clock, threads, or audio:
`push(frame)` on arrival and `pop()` once per 20 ms of playback, returning
`Play(frame)`, `Conceal`, or `Idle`. That makes every rule below testable.

| Situation | Behavior |
|-----------|----------|
| Someone starts talking | Return `Idle` until 3 frames (60 ms) are waiting, 3 pops have passed, or `end` has arrived; then start at the lowest `seq` |
| Next frame is present | Play it |
| Next frame is missing, later ones are here | It was lost: conceal it and move on |
| Buffer is empty | It may just be late: conceal, but **don't** move on |
| 5 conceals in a row with an empty buffer | Treat it as the end of speech (covers a lost `end`) |
| 5 conceals in a row, but later frames are here | Jump to the first of them. Honest senders never leave such a gap; without this, one bogus `seq` could mean hours of concealing |
| Frame marked `end` was played | Go idle; buffer again next time |
| Frame is a duplicate or at/before the last one played | Drop it |
| Buffer has never dipped below 5 frames in the last 2 s | Skip one frame to win back delay |
| More than 10 frames are waiting | Jump ahead, keeping the newest 3 |

Not moving on when the buffer is empty matters. Otherwise a lasting 20 ms
increase in network delay would make every later frame "too late", and the
speaker would go silent. Waiting lets the delay grow to fit, and the skip rule
shrinks it again.

The same two rules absorb clock drift. Sound cards that differ by 100 parts per
million gain or lose one frame about every three minutes of continuous speech.

### Playback

- The audio thread wakes about every 5 ms and tops up the playback ring buffer
  to 2 frames. The output device therefore sets the pace.
- Each speaker has their own Opus decoder. `Conceal` calls it with no data.
- Mixing is a sum, clamped to ±1.0.
- An empty ring buffer plays silence and counts as an underrun.

## Crate: `yodel-cli`

```
yodel-cli --nick tim [--no-audio] [--voice-stats] <host[:port]>
```

- An empty line toggles the mic and prints `* mic ON — press Enter to mute` or
  `* mic off`. The mic always starts off. Lines of only spaces are still ignored.
- `--no-audio` opens no devices, for tests and headless machines. Empty lines
  are then ignored, as in v0.
- If audio can't start, exit with an error that suggests `--no-audio`.
- Outgoing frames go straight from `on_frame` to `send_datagram`.
- Incoming datagrams get their own task, started after `Welcome`. Drop voice
  from unknown user IDs, so a straggler can't bring back someone who has left.
- On `UserLeft`, call `remove_speaker`.
- `--voice-stats` prints a line per speaker to stderr every 5 s: frames
  received, lost, late, and skipped, plus buffer depth and underruns.
- Existing CLI tests pass `--no-audio`.

## Dependencies

| Crate | Used by | Why |
|-------|---------|-----|
| `cpal` 0.18 | audio | Sound card access |
| `opus` 0.4 | audio | Codec |
| `rtrb` 0.4 | audio | Lock-free ring buffers for the callbacks |

Building the client now needs `libasound2-dev` and `cmake` on Ubuntu. Building
only the server (`cargo build -p yodel-server`) does not.

## Testing

**Automated, no sound card:**

- Voice types round-trip, and reject truncated or garbage input
- Every jitter buffer rule above, plus a seeded simulation with loss,
  reordering, delay spikes, and clock drift. Delay must stay bounded
- Encode → drop packets → jitter buffer → decode, checking the output length
- Server: voice reaches everyone but the speaker, carries the right `from`, and
  a bad datagram disconnects only its sender

**By ear, on one machine:**

- `cargo run -p yodel-audio --example loopback` plays your mic back through the
  whole pipeline, with no network. `--loss 5` drops 5% of frames.
- Two clients and a server on localhost. To simulate a bad network:

  ```
  sudo tc qdisc add dev lo root netem delay 40ms 10ms loss 3%
  sudo tc qdisc del dev lo root    # undo; this affects all localhost traffic
  ```

**Over a real network:** see the open question below.

## Build order (suggested commits)

1. `yodel-audio` scaffold; loopback example copying raw samples from mic to
   speakers through the ring buffers.
2. Opus encode and decode in the loopback.
3. Jitter buffer with its tests and simulation.
4. `AudioEngine`: audio thread, mixing, mic on/off; rebuild the loopback on it.
5. `yodel-proto` voice types; bump `PROTO_VERSION`.
6. Server relay and its integration tests.
7. Voice in the CLI: mic toggle, `--no-audio`, playback.
8. `--voice-stats`, device failure handling, README and DESIGN.md updates.

Steps 1–4 involve no network and steps 5–6 no sound card, so audio and network
bugs can't be confused for each other. [tasks.md](./tasks.md) breaks these down.

## Acceptance checklist

- [x] Loopback sounds clean for 5 minutes, with no underruns
- [x] Two clients on one machine hear each other
- [x] Three clients: two can talk at once and the third hears both
- [x] The mic starts off, and nothing is sent until it is turned on
- [x] Speech stays understandable with 3% loss and 10 ms of jitter
- [x] After a network stall, delay returns to normal within about 10 seconds
- [x] 10 minutes of continuous talking doesn't build up delay
- [x] Text chat works while people are talking
- [x] Killing a client mid-sentence doesn't disturb the others
- [x] A v0 client gets a readable `Rejected`
- [x] `yodel-server` builds without ALSA or CMake
- [x] All tests pass without a sound card; clippy is clean
- [x] Server on a VPS with both clients on one machine
- [ ] Conversation between two people on different networks (deferred until there is a UI to send people)

## Open question: testing on two machines

There is no second Linux machine at hand. Options:

- **Server on a cheap VPS, both clients here.** Voice crosses the real internet
  twice, and it also covers v0's unchecked two-machine demo. It does not test
  two different sound cards.
- **A friend on Linux joins.** The real thing, and the only full test of the
  definition of done.

Neither blocks build steps 1–8. `netem` and the simulation cover loss, jitter,
and clock drift until then.

## Known v1 debts (intentional)

- Mic toggle instead of hold-to-talk → **TUI / v3**
- No echo cancellation, so headphones required → **v5** (`sonora` looks promising)
- 48 kHz devices only, Linux only → **when a friend needs it** (`rubato` to resample)
- Fixed jitter target, no FEC → **if real networks show we need them**
- No rate limiting: a hostile client could flood the lobby with voice → **v5**
