//! Connects the audio engine to the network.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use quinn::Connection;
use yodel_audio::{AudioEngine, EncodedFrame};
use yodel_proto::{RelayedVoice, ServerMsg, User, VoiceFrame};

use crate::screen::sanitize;

const STATS_INTERVAL: Duration = Duration::from_secs(5);

pub struct Voice {
    /// `None` with `--no-audio`.
    engine: Option<AudioEngine>,
    /// Set once a device has failed. Voice doesn't come back after that.
    failed: Arc<AtomicBool>,
    mic_on: AtomicBool,
    /// Nicknames of everyone here, by user ID. Held while passing voice to the engine, so
    /// that a straggling datagram can't bring back someone who has just left.
    present: Mutex<HashMap<u64, String>>,
}

impl Voice {
    /// Opens the microphone and speakers, with the mic off.
    pub fn start(connection: Connection, users: &[User]) -> Result<Self> {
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
        Ok(Self::new(Some(engine), failed, users))
    }

    pub fn disabled(users: &[User]) -> Self {
        Self::new(None, Arc::default(), users)
    }

    fn new(engine: Option<AudioEngine>, failed: Arc<AtomicBool>, users: &[User]) -> Self {
        Self {
            engine,
            failed,
            mic_on: AtomicBool::new(false),
            present: Mutex::new(users.iter().map(name_by_id).collect()),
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

    pub fn mute(&self) {
        self.mic_on.store(false, Relaxed);
        if let Some(engine) = &self.engine {
            engine.set_transmitting(false);
        }
    }

    /// Keeps track of who is here.
    pub fn observe(&self, msg: &ServerMsg) {
        match msg {
            ServerMsg::UserJoined { user } => {
                self.present.lock().unwrap().extend([name_by_id(user)]);
            }
            ServerMsg::UserLeft { user_id } => {
                let mut present = self.present.lock().unwrap();
                present.remove(user_id);
                if let Some(engine) = &self.engine {
                    engine.remove_speaker(*user_id);
                }
            }
            _ => {}
        }
    }

    /// Prints a line about each speaker every few seconds, forever. The numbers
    /// are totals, except for the depth.
    pub async fn print_stats(&self) {
        let Some(engine) = &self.engine else { return };
        loop {
            tokio::time::sleep(STATS_INTERVAL).await;
            for speaker in engine.stats() {
                let present = self.present.lock().unwrap();
                let Some(name) = present.get(&speaker.from) else {
                    continue; // just left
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
            let present = self.present.lock().unwrap();
            if present.contains_key(&from) {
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

fn name_by_id(user: &User) -> (u64, String) {
    (user.id, sanitize(&user.nickname))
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
