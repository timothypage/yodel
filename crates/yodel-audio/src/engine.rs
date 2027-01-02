//! Ties the devices, the sender, and the mixer together on one thread.

use std::{
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use rtrb::{Consumer, Producer};

use crate::{
    Counters, EncodedFrame, FRAME_SAMPLES, Source, SpeakerStats, devices::Devices, mixer::Mixer,
    sender::Sender,
};

/// How often the audio thread checks the ring buffers.
const WAKE_INTERVAL: Duration = Duration::from_millis(5);

/// How long a device may go without a callback before we call it dead. They
/// normally come every 10 ms, but switching to another device takes a moment.
const STALL_TIMEOUT: Duration = Duration::from_secs(5);

/// How much audio to keep ready for the speakers.
const PLAYBACK_SAMPLES: usize = 2 * FRAME_SAMPLES;

/// Voice in and out through the default devices, until dropped.
///
/// If a device fails, voice stops for good and these methods do nothing.
pub struct AudioEngine {
    commands: mpsc::Sender<Command>,
    counters: Arc<Counters>,
    thread: Option<JoinHandle<()>>,
}

enum Command {
    SetTransmitting(bool),
    SetDeafened(bool),
    Receive(u64, EncodedFrame),
    RemoveSpeaker(u64),
    Stats(mpsc::Sender<Vec<SpeakerStats>>),
    Stop,
}

impl AudioEngine {
    /// Opens the default devices and starts the audio thread, with the mic off.
    ///
    /// These are called on that thread, and must not block:
    ///
    /// - `on_frame` with each frame to send
    /// - `on_talking` when someone starts (true) or stops talking. Everyone who
    ///   started also stops, including when they are removed or a device fails.
    /// - `on_error` at most once, if a device fails later on
    pub fn start(
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        mut on_talking: impl FnMut(Source, bool) + Send + 'static,
        on_error: impl FnOnce(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        let mut sender = Sender::new()?;
        let devices = Devices::open()?;
        let counters = devices.counters.clone();
        let (commands, commands_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let mut mixer = Mixer::default();
                let result = run(
                    devices,
                    &mut sender,
                    &mut mixer,
                    &commands_rx,
                    on_frame,
                    &mut on_talking,
                );
                if sender.stop_talking().is_some() {
                    on_talking(Source::Microphone, false);
                }
                mixer.remove_all();
                report_speakers(&mut mixer, &mut on_talking);
                if let Err(e) = result {
                    on_error(e);
                }
            })
            .context("failed to start the audio thread")?;
        Ok(Self {
            commands,
            counters,
            thread: Some(thread),
        })
    }

    /// Turns the mic on or off. Turning it off sends one last frame, marked `end`.
    pub fn set_transmitting(&self, on: bool) {
        self.send(Command::SetTransmitting(on));
    }

    /// Silences everyone, or stops doing so. They still count as talking.
    pub fn set_deafened(&self, deafened: bool) {
        self.send(Command::SetDeafened(deafened));
    }

    /// Plays a frame that arrived from another user.
    pub fn receive(&self, from: u64, frame: EncodedFrame) {
        self.send(Command::Receive(from, frame));
    }

    /// Forgets a user who has left.
    pub fn remove_speaker(&self, from: u64) {
        self.send(Command::RemoveSpeaker(from));
    }

    /// Everyone heard from so far, by user ID. Waits briefly for the audio thread.
    pub fn stats(&self) -> Vec<SpeakerStats> {
        let (reply, stats) = mpsc::channel();
        self.send(Command::Stats(reply));
        stats.recv().unwrap_or_default()
    }

    /// Glitches on this machine, as opposed to the network's.
    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    fn send(&self, command: Command) {
        // Fails only once the thread has stopped, which `on_error` reported.
        let _ = self.commands.send(command);
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The audio thread. Returns an error if audio can't continue.
fn run(
    mut devices: Devices,
    sender: &mut Sender,
    mixer: &mut Mixer,
    commands: &mpsc::Receiver<Command>,
    mut on_frame: impl FnMut(EncodedFrame),
    on_talking: &mut impl FnMut(Source, bool),
) -> Result<()> {
    let mut microphone = Watchdog::new(Instant::now());
    let mut speakers = Watchdog::new(Instant::now());
    loop {
        // Doubles as the sleep between checks.
        let mut next = commands.recv_timeout(WAKE_INTERVAL).ok();
        while let Some(command) = next {
            match command {
                Command::SetTransmitting(on) => {
                    if sender.set_transmitting(on)? {
                        discard(&mut devices.capture);
                    }
                }
                Command::SetDeafened(deafened) => mixer.set_deafened(deafened),
                Command::Receive(from, frame) => mixer.receive(from, frame)?,
                Command::RemoveSpeaker(from) => mixer.remove(from),
                Command::Stats(reply) => {
                    let _ = reply.send(mixer.stats());
                }
                Command::Stop => return Ok(()),
            }
            next = commands.try_recv().ok();
        }

        if let Ok(e) = devices.errors.try_recv() {
            return Err(e);
        }
        // Not every failure is reported. When PipeWire drops a stream, for one,
        // the callbacks just stop.
        let now = Instant::now();
        let counters = &devices.counters;
        ensure!(
            microphone.is_alive(counters.captures.load(Relaxed), now),
            "the microphone stopped responding"
        );
        ensure!(
            speakers.is_alive(counters.playbacks.load(Relaxed), now),
            "the speakers stopped responding"
        );
        drain_capture(&mut devices.capture, sender, &mut on_frame, on_talking)?;
        fill_playback(&mut devices.playback, mixer);
        report_speakers(mixer, on_talking);
    }
}

/// Notices when a device's callbacks stop coming.
struct Watchdog {
    callbacks: u64,
    changed_at: Instant,
}

impl Watchdog {
    fn new(now: Instant) -> Self {
        Self {
            callbacks: 0,
            changed_at: now,
        }
    }

    /// Takes the number of callbacks so far.
    fn is_alive(&mut self, callbacks: u64, now: Instant) -> bool {
        if callbacks != self.callbacks {
            self.callbacks = callbacks;
            self.changed_at = now;
        }
        now - self.changed_at < STALL_TIMEOUT
    }
}

/// Handles every full frame the microphone has captured.
fn drain_capture(
    capture: &mut Consumer<f32>,
    sender: &mut Sender,
    on_frame: &mut impl FnMut(EncodedFrame),
    on_talking: &mut impl FnMut(Source, bool),
) -> Result<()> {
    let mut samples = [0.0; FRAME_SAMPLES];
    while capture.pop_entire_slice(&mut samples).is_ok() {
        let (frame, talking) = sender.process(&samples)?;
        if let Some(frame) = frame {
            on_frame(frame);
        }
        if let Some(talking) = talking {
            on_talking(Source::Microphone, talking);
        }
    }
    Ok(())
}

/// Tops up the playback ring. The speakers empty it at their own pace, and that
/// pace drives the mixer.
fn fill_playback(playback: &mut Producer<f32>, mixer: &mut Mixer) {
    while playback.buffer().capacity() - playback.slots() + FRAME_SAMPLES <= PLAYBACK_SAMPLES {
        playback
            .push_entire_slice(&mixer.mix())
            .expect("the ring is larger than PLAYBACK_SAMPLES");
    }
}

fn report_speakers(mixer: &mut Mixer, on_talking: &mut impl FnMut(Source, bool)) {
    for (from, talking) in mixer.take_changes() {
        on_talking(Source::Speaker(from), talking);
    }
}

/// Throws away everything captured so far.
fn discard(capture: &mut Consumer<f32>) {
    if let Ok(chunk) = capture.read_chunk(capture.slots()) {
        chunk.commit_all();
    }
}

#[cfg(test)]
mod tests {
    use rtrb::RingBuffer;

    use super::*;

    #[test]
    fn watchdog_notices_when_callbacks_stop() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut watchdog = Watchdog::new(start);
        assert!(watchdog.is_alive(0, at(4))); // slow to start
        assert!(watchdog.is_alive(1, at(6)));
        assert!(watchdog.is_alive(1, at(10)));
        assert!(watchdog.is_alive(2, at(12))); // back after a pause
        assert!(watchdog.is_alive(2, at(16)));
        assert!(!watchdog.is_alive(2, at(17)));
    }

    #[test]
    fn capture_is_cut_into_whole_frames() {
        let (mut mic, mut capture) = RingBuffer::new(10 * FRAME_SAMPLES);
        let mut sender = Sender::new().unwrap();
        sender.set_transmitting(true).unwrap();
        let mut seqs = Vec::new();
        let mut talking = Vec::new();

        // 7 × 700 samples is 5 frames and 100 samples.
        for _ in 0..7 {
            mic.push_entire_slice(&[0.1; 700]).unwrap();
            drain_capture(
                &mut capture,
                &mut sender,
                &mut |f| seqs.push(f.seq),
                &mut |source, on| talking.push((source, on)),
            )
            .unwrap();
        }
        // A constant 0.1 is an offset, not a sound.
        assert_eq!(talking, []);
        assert_eq!(seqs, [0, 1, 2, 3, 4]);
        assert_eq!(capture.slots(), 100);

        discard(&mut capture);
        assert_eq!(capture.slots(), 0);
    }

    #[test]
    fn capture_is_discarded_while_the_mic_is_off() {
        let (mut mic, mut capture) = RingBuffer::new(10 * FRAME_SAMPLES);
        let mut sender = Sender::new().unwrap();
        mic.push_entire_slice(&[0.1; 3 * FRAME_SAMPLES]).unwrap();
        drain_capture(
            &mut capture,
            &mut sender,
            &mut |_| panic!("sent a frame"),
            &mut |_, _| panic!("talked"),
        )
        .unwrap();
        assert_eq!(capture.slots(), 0);
    }

    #[test]
    fn playback_is_topped_up_to_two_frames() {
        let (mut playback, mut speakers) = RingBuffer::new(10 * FRAME_SAMPLES);
        let mut mixer = Mixer::default();
        fill_playback(&mut playback, &mut mixer);
        assert_eq!(speakers.slots(), PLAYBACK_SAMPLES);

        speakers.pop_entire_slice(&mut [0.0; 480]).unwrap();
        fill_playback(&mut playback, &mut mixer);
        assert_eq!(speakers.slots(), PLAYBACK_SAMPLES - 480);

        speakers.pop_entire_slice(&mut [0.0; 480]).unwrap();
        fill_playback(&mut playback, &mut mixer);
        assert_eq!(speakers.slots(), PLAYBACK_SAMPLES);
    }
}
