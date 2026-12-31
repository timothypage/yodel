//! Opus, set up for speech in 20 ms frames.

use anyhow::{Context, Result, ensure};
use opus::{Application, Bitrate, Channels};

use crate::{FRAME_SAMPLES, SAMPLE_RATE};

const BITRATE: i32 = 32_000;

/// Longest encoded frame. Opus lowers the quality rather than exceed it, though
/// at our bitrate frames are normally around 80 bytes.
const MAX_ENCODED_BYTES: usize = 500;

/// One 20 ms frame of samples.
pub type Samples = [f32; FRAME_SAMPLES];

pub struct Encoder(opus::Encoder);

impl Encoder {
    pub fn new() -> Result<Self> {
        let mut encoder = opus::Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip)
            .context("failed to create an Opus encoder")?;
        // Opus's own default bitrate is much higher.
        encoder.set_bitrate(Bitrate::Bits(BITRATE))?;
        encoder.set_inband_fec(false)?;
        encoder.set_dtx(false)?;
        Ok(Self(encoder))
    }

    pub fn encode(&mut self, samples: &Samples) -> Result<Vec<u8>> {
        self.0
            .encode_vec_float(samples, MAX_ENCODED_BYTES)
            .context("failed to encode audio")
    }

    /// Forgets earlier audio, for the start of a new stretch of speech.
    pub fn reset(&mut self) -> Result<()> {
        self.0
            .reset_state()
            .context("failed to reset the Opus encoder")
    }
}

/// Decodes one speaker. Opus carries state from frame to frame, so each speaker
/// needs their own.
pub struct Decoder(opus::Decoder);

impl Decoder {
    pub fn new() -> Result<Self> {
        let decoder = opus::Decoder::new(SAMPLE_RATE, Channels::Mono)
            .context("failed to create an Opus decoder")?;
        Ok(Self(decoder))
    }

    /// Decodes a frame. The data may come from anyone, so expect errors.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Samples> {
        // Opus takes empty input to mean a lost frame.
        ensure!(!frame.is_empty(), "empty Opus frame");
        self.run(frame)
    }

    /// Makes up a plausible frame to stand in for a missing one.
    pub fn conceal(&mut self) -> Result<Samples> {
        self.run(&[])
    }

    fn run(&mut self, frame: &[u8]) -> Result<Samples> {
        let mut samples = [0.0; FRAME_SAMPLES];
        let len = self
            .0
            .decode_float(frame, &mut samples, false)
            .context("failed to decode audio")?;
        ensure!(
            len == FRAME_SAMPLES,
            "expected {FRAME_SAMPLES} samples in an Opus frame, got {len}"
        );
        Ok(samples)
    }
}

#[cfg(test)]
pub mod tests {
    use std::f32::consts::TAU;

    use super::*;

    /// The `n`th frame of a steady 440 Hz tone.
    pub fn tone(n: usize) -> Samples {
        std::array::from_fn(|i| {
            let t = (n * FRAME_SAMPLES + i) as f32 / SAMPLE_RATE as f32;
            0.5 * (TAU * 440.0 * t).sin()
        })
    }

    /// Loud, hard-to-compress pseudo-random samples.
    fn noise(seed: &mut u32) -> Samples {
        std::array::from_fn(|_| {
            *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
    }

    pub fn rms(samples: &Samples) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn a_tone_survives_the_round_trip() {
        let (mut encoder, mut decoder) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        let mut last = [0.0; FRAME_SAMPLES];
        for n in 0..20 {
            last = decoder.decode(&encoder.encode(&tone(n)).unwrap()).unwrap();
        }
        let (before, after) = (rms(&tone(19)), rms(&last));
        assert!((after / before - 1.0).abs() < 0.2, "{before} -> {after}");
    }

    #[test]
    fn frames_stay_small() {
        let mut encoder = Encoder::new().unwrap();
        let mut seed = 1;
        let sizes: Vec<usize> = (0..100)
            .map(|_| encoder.encode(&noise(&mut seed)).unwrap().len())
            .collect();
        assert!(sizes.iter().all(|&len| len < 500), "{sizes:?}");
        // 32 kbps is 80 bytes per frame. This fails if the bitrate isn't applied.
        let average = sizes.iter().sum::<usize>() / sizes.len();
        assert!((40..=120).contains(&average), "average {average}");
    }

    #[test]
    fn conceals_after_a_normal_frame() {
        let (mut encoder, mut decoder) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        for n in 0..5 {
            decoder.decode(&encoder.encode(&tone(n)).unwrap()).unwrap();
        }
        // It should continue the tone, not leave a hole.
        assert!(rms(&decoder.conceal().unwrap()) > 0.1);
    }

    #[test]
    fn conceals_before_any_frame() {
        assert_eq!(rms(&Decoder::new().unwrap().conceal().unwrap()), 0.0);
    }

    #[test]
    fn rejects_bad_frames_and_recovers() {
        let mut decoder = Decoder::new().unwrap();
        assert!(decoder.decode(&[]).is_err());
        assert!(decoder.decode(&[0xff; 7]).is_err());

        // Valid Opus, but 10 ms instead of 20.
        let mut other = opus::Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip).unwrap();
        let short = other.encode_vec_float(&tone(0)[..480], 500).unwrap();
        assert!(decoder.decode(&short).is_err());

        let good = Encoder::new().unwrap().encode(&tone(0)).unwrap();
        decoder.decode(&good).unwrap();
    }

    #[test]
    fn garbage_never_panics() {
        let mut decoder = Decoder::new().unwrap();
        let mut seed = 7;
        for len in 1..500 {
            let bytes: Vec<u8> = noise(&mut seed)[..len]
                .iter()
                .map(|s| (s * 127.0) as i8 as u8)
                .collect();
            let _ = decoder.decode(&bytes); // some garbage is valid Opus
        }
    }
}
