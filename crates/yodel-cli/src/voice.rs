//! Connects the audio engine to the network.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use quinn::Connection;
use yodel_audio::{AudioEngine, EncodedFrame};
use yodel_proto::{RelayedVoice, ServerMsg, VoiceFrame};

use crate::roster::Roster;

const STATS_INTERVAL: Duration = Duration::from_secs(5);

pub struct Voice {
    /// `None` with `--no-audio`.
    engine: Option<AudioEngine>,
    /// Set once a device has failed. Voice doesn't come back after that.
    failed: Arc<AtomicBool>,
    mic_on: AtomicBool,
    /// Stays locked while passing voice to the engine, so that a straggling
    /// datagram can't bring back someone who has just left the channel.
    roster: Arc<Mutex<Roster>>,
}

impl Voice {
    /// Opens the microphone and speakers, with the mic off.
    pub fn start(connection: Connection, roster: Arc<Mutex<Roster>>) -> Result<Self> {
        let failed = Arc::new(AtomicBool::new(false));
        let engine = AudioEngine::start(move |frame| send(&connection, &frame), {
            let failed = failed.clone();
            move |e| {
                failed.store(true, Relaxed);
                eprintln!("* voice stopped: {e:#}");
                eprintln!("* text chat still works; restart yodel-cli to get voice back");
            }
        })
        .context("could not start audio (use --no-audio for text chat only)")?;
        Ok(Self::new(Some(engine), failed, roster))
    }

    pub fn disabled(roster: Arc<Mutex<Roster>>) -> Self {
        Self::new(None, Arc::default(), roster)
    }

    fn new(
        engine: Option<AudioEngine>,
        failed: Arc<AtomicBool>,
        roster: Arc<Mutex<Roster>>,
    ) -> Self {
        Self {
            engine,
            failed,
            mic_on: AtomicBool::new(false),
            roster,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.engine.is_some()
    }

    /// Switches the mic on or off, and returns the line to print.
    pub fn toggle_mic(&self) -> Option<&'static str> {
        let engine = self.engine.as_ref()?;
        if self.failed.load(Relaxed) {
            return Some("* voice has stopped; restart yodel-cli to get it back");
        }
        let on = !self.mic_on.fetch_xor(true, Relaxed);
        engine.set_transmitting(on);
        Some(if on {
            "* mic ON — press Enter to mute"
        } else {
            "* mic off"
        })
    }

    /// Turns the mic off. Returns whether it was on.
    pub fn mute(&self) -> bool {
        if let Some(engine) = &self.engine {
            engine.set_transmitting(false);
        }
        self.mic_on.swap(false, Relaxed) && !self.failed.load(Relaxed)
    }

    /// Updates the roster, and stops playing anyone who has left our channel.
    pub fn observe(&self, msg: &ServerMsg) {
        let mut roster = self.roster.lock().unwrap();
        let silenced = roster.apply(msg);
        self.remove_speakers(silenced);
    }

    /// Moves us to another channel in the roster, and stops playing everyone in
    /// the old one.
    pub fn move_to(&self, channel_id: u64) {
        let mut roster = self.roster.lock().unwrap();
        let silenced = roster.move_to(channel_id);
        self.remove_speakers(silenced);
    }

    /// Call with the roster locked.
    fn remove_speakers(&self, user_ids: impl IntoIterator<Item = u64>) {
        if let Some(engine) = &self.engine {
            for user_id in user_ids {
                engine.remove_speaker(user_id);
            }
        }
    }

    /// Prints a line about each speaker every few seconds, forever. The numbers
    /// are totals, except for the depth.
    pub async fn print_stats(&self) {
        let Some(engine) = &self.engine else { return };
        loop {
            tokio::time::sleep(STATS_INTERVAL).await;
            for speaker in engine.stats() {
                let name = {
                    let roster = self.roster.lock().unwrap();
                    if !roster.hears(speaker.from) {
                        continue; // just left
                    }
                    roster.nickname(speaker.from)
                };
                let j = speaker.jitter;
                let underruns = engine.counters().underruns.load(Relaxed);
                eprintln!(
                    "* {name}: received {}, lost {}, late {}, skipped {}, depth {}, underruns {underruns}",
                    j.received, j.lost, j.late, j.skipped, j.depth
                );
            }
        }
    }

    /// Plays voice from the server until the connection ends.
    pub async fn receive(&self, connection: &Connection) {
        while let Ok(datagram) = connection.read_datagram().await {
            let Some(engine) = &self.engine else { continue };
            // One bad datagram is no worse than a lost one.
            let Ok(RelayedVoice { from, frame }) = RelayedVoice::decode(&datagram) else {
                continue;
            };
            let roster = self.roster.lock().unwrap();
            if roster.hears(from) {
                let frame = EncodedFrame {
                    seq: frame.seq,
                    end: frame.end,
                    opus: frame.opus.to_vec(),
                };
                engine.receive(from, frame);
            }
        }
    }
}

/// Runs on the audio thread. Neither step waits, and a frame that can't be sent
/// is simply lost.
fn send(connection: &Connection, frame: &EncodedFrame) {
    let frame = VoiceFrame {
        seq: frame.seq,
        end: frame.end,
        opus: &frame.opus,
    };
    if let Ok(datagram) = frame.encode() {
        let _ = connection.send_datagram(datagram.into());
    }
}
