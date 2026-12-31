//! Yodel audio: sound card access and Opus for voice chat. No networking and no async.
//!
//! All audio is 48 kHz mono `f32`.

mod codec;
mod devices;
mod jitter;

pub use codec::{Decoder, Encoder, Samples};
pub use devices::{Counters, Devices};
pub use jitter::{JitterBuffer, JitterStats, Pop};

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
