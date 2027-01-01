# Yodel v1 Tasks

Goal: talk to each other from the terminal. Spec: [design.md](./design.md).

Tasks run in order; each ends in something you can check and is roughly one
commit. Tasks 1–4 need no network and tasks 5–6 need no sound card. Tasks 5–6
don't depend on 1–4, so they can be done first if you want a break from audio.

🎧 marks checks that need a person with headphones.

## 0. Setup

- [x] Install `libasound2-dev` and `cmake`
- [x] Confirm the default devices open at 48 kHz mono with 480-sample buffers
- [x] Commit the docs move: `docs/specs/`, trimmed DESIGN.md, `v0_tasks.md` removed

## 1. Raw loopback

- [x] Create `yodel-audio` (lib); add `cpal` and `rtrb` to `[workspace.dependencies]`
- [x] Open the default input and output: 48 kHz, mono, `f32`, `BufferSize::Fixed(480)`
- [x] Errors name the device and the settings it refused
- [x] Callbacks only copy to or from an `rtrb` ring buffer; count overruns and underruns with atomics
- [x] An empty playback ring plays silence, never stale samples
- [x] `examples/loopback.rs`: mic → ring → thread → ring → speakers

Don't assume a callback always gets 480 samples; handle any length. Dropping a
`cpal` stream stops it, so something must own both for as long as audio runs.

**Done when:** 🎧 you hear yourself cleanly through the loopback, and
`cargo build -p yodel-server` pulls in neither `cpal` nor `opus`.

## 2. Opus

- [x] Add `opus`; encoder set to `Voip`, 32 kbps, 20 ms, FEC and DTX off
- [x] Decoder wrapper with `decode(frame)` and `conceal()`, both returning 960 samples
- [x] Collect captured samples into exact 960-sample frames
- [x] Put encode → decode into the loopback
- [x] Tests: output length, frames stay under 500 bytes, `conceal()` works after a normal frame, garbage input is an error and not a panic

**Done when:** tests pass, and 🎧 the loopback still sounds clean.

## 3. Jitter buffer

A plain data structure: no clock, threads, or audio. This is the trickiest part
of v1, so it gets its own commit and the most tests.

- [x] `push(frame)` and `pop() -> Play(frame) | Conceal | Idle`
- [x] Start of speech: wait for 3 frames, 3 pops, or `end`; start at the lowest `seq`
- [x] Missing frame with later ones waiting: conceal and move on
- [x] Empty buffer: conceal without moving on; go idle after 5 in a row
- [x] Go idle after playing the `end` frame
- [x] Drop duplicates and frames at or before the last one played, including across a pause
- [x] Win back delay: skip one frame if depth stayed at 5 or more for 2 s; above 10 frames, keep the newest 3
- [x] Counters: received, lost, late, skipped, current depth
- [x] One unit test per row of the design's behavior table
- [x] Seeded simulation with loss, reordering, delay spikes, and clock drift

In the simulation, assert that depth stays bounded, `seq` never goes backwards,
and speech always resumes after a stall.

**Done when:** `cargo test -p yodel-audio` passes without a sound card.

## 4. `AudioEngine`

- [x] Audio thread: wake about every 5 ms, encode captured frames, keep 2 frames in the playback ring
- [x] `start`, `set_transmitting`, `receive`, `remove_speaker`, `stats`, as in the design
- [x] Mic off: send one last frame with `end: true`, then discard samples
- [x] Mic on: discard anything still in the capture ring and reset the encoder
- [x] `seq` keeps counting across mic toggles
- [x] One jitter buffer and decoder per speaker, created on their first frame
- [x] Mix by summing, then clamp to ±1.0
- [x] Report a device failure once through `on_error`
- [x] Dropping the engine stops the thread and closes the devices
- [x] Rebuild the loopback on `AudioEngine`, with `--loss <percent>`
- [x] Tests: mixing two speakers and clamping; encode → drop packets → jitter buffer → decode gives the right length

Keep the per-frame work (encode, mix) in functions that don't touch `cpal`, so
the tests can call them directly.

**Done when:** 🎧 the loopback runs for 5 minutes with no underruns, and speech
is understandable with `--loss 5`.

## 5. `yodel-proto`: voice types

- [x] `VoiceFrame`, `RelayedVoice`, `MAX_OPUS_BYTES`, with encode and decode helpers
- [x] Decoding rejects Opus data over `MAX_OPUS_BYTES`
- [x] Bump `PROTO_VERSION` to 1; keep ALPN at `yodel/0` and update its comment
- [x] Tests: round-trip, every truncation, garbage, the size limit, and that the largest `RelayedVoice` stays under 1,000 bytes

**Done when:** `cargo test -p yodel-proto` passes, and a client claiming
version 0 is still rejected readably.

## 6. Server relay

- [x] Voice loop per session: `read_datagram` → decode → add `from` → send to everyone else
- [x] `ServerState::voice` sends to all sessions but the speaker's and ignores failed sends
- [x] A malformed datagram disconnects its sender with a protocol error
- [x] Set `datagram_send_buffer_size` to 4 KiB
- [x] Integration tests: two listeners receive it, the speaker doesn't, `from` is right, and a bad datagram drops only its sender
- [x] Integration test: chat still arrives while voice is flowing

Datagrams can be lost even on loopback, so tests should send several and wait
for one, not expect an exact count.

**Done when:** `cargo test -p yodel-server` passes.

## 7. Voice in the CLI

- [x] `--no-audio`; use it in the existing CLI tests
- [x] Start the engine after `Welcome`; on failure, exit and suggest `--no-audio`
- [x] Set the client's `datagram_send_buffer_size` to 4 KiB
- [x] `on_frame` → `send_datagram`
- [x] Receive task: `read_datagram` → decode → `receive`; drop voice from unknown users
- [x] Empty line toggles the mic and prints its state; lines of only spaces are ignored
- [x] `UserLeft` calls `remove_speaker`
- [x] Ctrl-C and Ctrl-D still exit promptly with the mic on
- [x] Test: with `--no-audio`, an empty line does nothing

The receive task needs to know who is present, but `Screen` owns that list
today. Share just the set of user IDs, not the whole `Screen`.

**Done when:** 🎧 two clients on one machine hear each other, and nothing is
sent until the mic is turned on.

## 8. Diagnostics and failures

- [x] `--voice-stats`: one line per speaker on stderr every 5 s
- [x] Device failure mid-session prints a message and leaves text chat running
- [x] README: build dependencies, mic toggle, headphones, `--no-audio`
- [x] DESIGN.md: add `yodel-audio` to the workspace layout

**Done when:** stats show loss when `netem` adds some, and chat survives a
device failure.

## 9. Acceptance

Automated or quick to check:

- [x] All tests pass without a sound card; clippy and `cargo fmt --check` are clean
- [x] `yodel-server` builds without ALSA or CMake (try a clean container)
- [x] A v0 client gets a readable `Rejected`

🎧 On one machine:

- [x] Three clients: two talk at once and the third hears both
- [x] Speech is understandable with `netem` at 3% loss and 10 ms of jitter
- [x] After a network stall, delay returns to normal within about 10 seconds
- [x] 10 minutes of continuous talking doesn't build up delay
- [x] Text chat works while people are talking
- [x] Killing a client mid-sentence doesn't disturb the others

🎧 Over a real network (see the design's open question):

- [x] Server on a VPS, both clients here; this also covers most of v0's unchecked demo
- [ ] Conversation between two people on different networks (deferred until there is a UI to send people)

## Not in v1

Hold-to-talk, TUI, echo cancellation, resampling, device selection, FEC, voice
activity detection, mute/deafen, macOS and Windows. See the design for where
each lands.
