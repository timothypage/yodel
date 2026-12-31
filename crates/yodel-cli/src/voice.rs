//! Connects the audio engine to the network.

use std::{
    collections::HashSet,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use anyhow::{Context, Result};
use quinn::Connection;
use yodel_audio::{AudioEngine, EncodedFrame};
use yodel_proto::{RelayedVoice, ServerMsg, User, VoiceFrame};

pub struct Voice {
    /// `None` with `--no-audio`.
    engine: Option<AudioEngine>,
    mic_on: AtomicBool,
    /// User IDs of everyone here. Held while passing voice to the engine, so
    /// that a straggling datagram can't bring back someone who has just left.
    present: Mutex<HashSet<u64>>,
}

impl Voice {
    /// Opens the microphone and speakers, with the mic off.
    pub fn start(connection: Connection, users: &[User]) -> Result<Self> {
        let engine = AudioEngine::start(
            move |frame| send(&connection, &frame),
            |e| eprintln!("* voice stopped: {e:#}\n* text chat still works; restart to talk again"),
        )
        .context("could not start audio (use --no-audio for text chat only)")?;
        Ok(Self::new(Some(engine), users))
    }

    pub fn disabled(users: &[User]) -> Self {
        Self::new(None, users)
    }

    fn new(engine: Option<AudioEngine>, users: &[User]) -> Self {
        Self {
            engine,
            mic_on: AtomicBool::new(false),
            present: Mutex::new(users.iter().map(|u| u.id).collect()),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.engine.is_some()
    }

    /// Switches the mic on or off, and returns the line to print.
    pub fn toggle_mic(&self) -> Option<&'static str> {
        let engine = self.engine.as_ref()?;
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
                self.present.lock().unwrap().insert(user.id);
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

    /// Plays voice from the server until the connection ends.
    pub async fn receive(&self, connection: &Connection) {
        while let Ok(datagram) = connection.read_datagram().await {
            let Some(engine) = &self.engine else { continue };
            // One bad datagram is no worse than a lost one.
            let Ok(RelayedVoice { from, frame }) = RelayedVoice::decode(&datagram) else {
                continue;
            };
            let present = self.present.lock().unwrap();
            if present.contains(&from) {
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
