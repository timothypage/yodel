//! Ties the devices, the sender, and the mixer together on one thread.

use std::{
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result};
use rtrb::{Consumer, Producer};

use crate::{
    Counters, EncodedFrame, FRAME_SAMPLES, SpeakerStats, devices::Devices, mixer::Mixer,
    sender::Sender,
};

/// How often the audio thread checks the ring buffers.
const WAKE_INTERVAL: Duration = Duration::from_millis(5);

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
    Receive(u64, EncodedFrame),
    RemoveSpeaker(u64),
    Stats(mpsc::Sender<Vec<SpeakerStats>>),
    Stop,
}

impl AudioEngine {
    /// Opens the default devices and starts the audio thread, with the mic off.
    ///
    /// `on_frame` is called on that thread with each frame to send, and must
    /// not block. `on_error` is called at most once, if a device fails later on.
    pub fn start(
        on_frame: impl FnMut(EncodedFrame) + Send + 'static,
        on_error: impl FnOnce(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        let sender = Sender::new()?;
        let devices = Devices::open()?;
        let counters = devices.counters.clone();
        let (commands, commands_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                if let Err(e) = run(devices, sender, &commands_rx, on_frame) {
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
    mut sender: Sender,
    commands: &mpsc::Receiver<Command>,
    mut on_frame: impl FnMut(EncodedFrame),
) -> Result<()> {
    let mut mixer = Mixer::default();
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
        drain_capture(&mut devices.capture, &mut sender, &mut on_frame)?;
        fill_playback(&mut devices.playback, &mut mixer);
    }
}

/// Handles every full frame the microphone has captured.
fn drain_capture(
    capture: &mut Consumer<f32>,
    sender: &mut Sender,
    on_frame: &mut impl FnMut(EncodedFrame),
) -> Result<()> {
    let mut samples = [0.0; FRAME_SAMPLES];
    while capture.pop_entire_slice(&mut samples).is_ok() {
        if let Some(frame) = sender.process(&samples)? {
            on_frame(frame);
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
    fn capture_is_cut_into_whole_frames() {
        let (mut mic, mut capture) = RingBuffer::new(10 * FRAME_SAMPLES);
        let mut sender = Sender::new().unwrap();
        sender.set_transmitting(true).unwrap();
        let mut seqs = Vec::new();

        // 7 × 700 samples is 5 frames and 100 samples.
        for _ in 0..7 {
            mic.push_entire_slice(&[0.1; 700]).unwrap();
            drain_capture(&mut capture, &mut sender, &mut |f| seqs.push(f.seq)).unwrap();
        }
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
        drain_capture(&mut capture, &mut sender, &mut |_| panic!("sent a frame")).unwrap();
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
