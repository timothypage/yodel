//! Yodel audio: microphone, speakers, and everything between them and the
//! network. No networking and no async: Opus frames go in and out of
//! [`AudioEngine`], and the caller moves them.
//!
//! All audio is 48 kHz mono `f32`.

mod codec;
mod devices;
mod engine;
mod jitter;
mod mixer;
mod sender;
mod talking;

pub use codec::{Encoder, Samples};
pub use devices::Counters;
pub use engine::AudioEngine;
pub use jitter::JitterStats;

pub const SAMPLE_RATE: u32 = 48_000;

/// Samples in one 20 ms frame, the unit everything outside the callbacks uses.
pub const FRAME_SAMPLES: usize = 960;

/// One encoded frame, as it travels between clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedFrame {
    /// Goes up by one per frame sent, including across pauses.
    pub seq: u32,
    /// Last frame before the mic went off.
    pub end: bool,
    pub opus: Vec<u8>,
}

/// Where a voice comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Our own.
    Microphone,
    /// Another user, by ID.
    Speaker(u64),
}

/// How well we are hearing one speaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeakerStats {
    pub from: u64,
    pub jitter: JitterStats,
}
