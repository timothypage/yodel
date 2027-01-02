//! Connects the audio engine to the network.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use anyhow::Result;
use quinn::Connection;
use yodel_audio::{AudioEngine, EncodedFrame, JitterStats, Source};
use yodel_proto::{RelayedVoice, VoiceFrame};

use crate::{
    event::{Event, EventSender},
    roster::Roster,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicState {
    /// Voice was never started.
    Unavailable,
    /// A device failed. Voice doesn't come back after that.
    Failed,
    Off,
    On,
}

/// How well we are hearing one speaker. The numbers are totals, except for the
/// depth.
#[derive(Debug, Clone)]
pub struct SpeakerStats {
    pub nickname: String,
    pub jitter: JitterStats,
    /// On this machine, so the same for every speaker.
    pub underruns: u64,
}

#[derive(Default)]
struct Switches {
    mic_on: bool,
    deafened: bool,
}

pub struct Voice {
    /// Empty until voice is started.
    engine: OnceLock<AudioEngine>,
    failed: Arc<AtomicBool>,
    /// Stays locked while telling the engine, so that the two can't disagree.
    switches: Mutex<Switches>,
    /// Stays locked while passing voice to the engine, so that a straggling
    /// datagram can't bring back someone who has just left the channel.
    roster: Arc<Mutex<Roster>>,
}

impl Voice {
    pub fn new(roster: Arc<Mutex<Roster>>) -> Self {
        Self {
            engine: OnceLock::new(),
            failed: Arc::default(),
            switches: Mutex::default(),
            roster,
        }
    }

    /// Opens the microphone and speakers, with the mic off.
    pub fn start(&self, connection: Connection, events: EventSender) -> Result<()> {
        if self.engine.get().is_some() {
            return Ok(());
        }
        let failed = self.failed.clone();
        let our_id = self.roster.lock().unwrap().user_id();
        let talking_events = events.clone();
        let engine = AudioEngine::start(
            move |frame| send(&connection, &frame),
            move |source, talking| {
                let user_id = match source {
                    Source::Microphone => our_id,
                    Source::Speaker(user_id) => user_id,
                };
                talking_events.send(Event::Talking { user_id, talking });
            },
            move |e| {
                failed.store(true, Relaxed);
                let reason = format!("{e:#}");
                events.send(Event::VoiceFailed { reason });
            },
        )?;
        // If someone else was faster, theirs stays and ours is closed.
        let _ = self.engine.set(engine);
        Ok(())
    }

    pub fn mic(&self) -> MicState {
        self.state(self.switches.lock().unwrap().mic_on)
    }

    /// Switches the mic on or off, if it works. Turning it on ends deafening.
    /// Returns its new state.
    pub fn set_mic(&self, on: bool) -> MicState {
        let mut switches = self.switches.lock().unwrap();
        if let Some(engine) = self.engine.get() {
            if on && switches.deafened {
                engine.set_deafened(false);
                switches.deafened = false;
            }
            engine.set_transmitting(on);
            switches.mic_on = on;
        }
        self.state(switches.mic_on)
    }

    pub fn is_deafened(&self) -> bool {
        self.switches.lock().unwrap().deafened
    }

    /// Deafening also turns the mic off. Ending it doesn't turn it back on.
    pub fn set_deafened(&self, deafened: bool) {
        let mut switches = self.switches.lock().unwrap();
        if let Some(engine) = self.engine.get() {
            if deafened {
                engine.set_transmitting(false);
                switches.mic_on = false;
            }
            engine.set_deafened(deafened);
            switches.deafened = deafened;
        }
    }

    /// Turns the mic off. Returns whether it was on.
    pub fn mute(&self) -> bool {
        let was_on = self.mic() == MicState::On;
        self.set_mic(false);
        was_on
    }

    fn state(&self, mic_on: bool) -> MicState {
        if self.engine.get().is_none() {
            MicState::Unavailable
        } else if self.failed.load(Relaxed) {
            MicState::Failed
        } else if mic_on {
            MicState::On
        } else {
            MicState::Off
        }
    }

    /// Stops playing these users. Call with the roster locked.
    pub fn remove_speakers(&self, user_ids: impl IntoIterator<Item = u64>) {
        if let Some(engine) = self.engine.get() {
            for user_id in user_ids {
                engine.remove_speaker(user_id);
            }
        }
    }

    pub fn stats(&self) -> Vec<SpeakerStats> {
        let Some(engine) = self.engine.get() else {
            return Vec::new();
        };
        // Before locking the roster, because this waits.
        let speakers = engine.stats();
        let underruns = engine.counters().underruns.load(Relaxed);
        let roster = self.roster.lock().unwrap();
        speakers
            .into_iter()
            .filter(|speaker| roster.hears(speaker.from)) // or they just left
            .map(|speaker| SpeakerStats {
                nickname: roster.nickname(speaker.from),
                jitter: speaker.jitter,
                underruns,
            })
            .collect()
    }

    /// Plays voice from the server until the connection ends.
    pub async fn receive(&self, connection: &Connection) {
        while let Ok(datagram) = connection.read_datagram().await {
            let Some(engine) = self.engine.get() else {
                continue;
            };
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

impl Drop for Voice {
    /// Closing the devices blocks, and the last owner can be an async task.
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            std::thread::spawn(move || drop(engine));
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
