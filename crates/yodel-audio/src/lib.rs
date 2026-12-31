//! Yodel audio: sound card access for voice chat. No networking and no async.
//!
//! All audio is 48 kHz mono `f32`.

mod devices;

pub use devices::{Counters, Devices};

pub const SAMPLE_RATE: u32 = 48_000;

/// Samples in one 20 ms frame, the unit everything outside the callbacks uses.
pub const FRAME_SAMPLES: usize = 960;
