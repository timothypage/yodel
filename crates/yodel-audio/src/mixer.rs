//! The listening half: turns everyone's frames into one stream of samples.

use std::collections::{BTreeMap, btree_map::Entry};

use anyhow::Result;

use crate::{
    EncodedFrame, FRAME_SAMPLES, SpeakerStats,
    codec::{Decoder, Samples},
    jitter::{JitterBuffer, Pop},
};

#[derive(Default)]
pub struct Mixer {
    speakers: BTreeMap<u64, Speaker>,
}

struct Speaker {
    jitter: JitterBuffer,
    decoder: Decoder,
}

impl Mixer {
    /// Adds a frame that just arrived. A speaker's first frame registers them.
    pub fn receive(&mut self, from: u64, frame: EncodedFrame) -> Result<()> {
        let speaker = match self.speakers.entry(from) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Speaker {
                jitter: JitterBuffer::default(),
                decoder: Decoder::new()?,
            }),
        };
        speaker.jitter.push(frame);
        Ok(())
    }

    pub fn remove(&mut self, from: u64) {
        self.speakers.remove(&from);
    }

    /// Produces the next 20 ms of playback.
    pub fn mix(&mut self) -> Samples {
        let mut mix = [0.0; FRAME_SAMPLES];
        for speaker in self.speakers.values_mut() {
            if let Some(samples) = speaker.next_samples() {
                for (sum, sample) in mix.iter_mut().zip(samples) {
                    *sum += sample;
                }
            }
        }
        mix.map(|sum| sum.clamp(-1.0, 1.0))
    }

    pub fn stats(&self) -> Vec<SpeakerStats> {
        let stats = self.speakers.iter().map(|(&from, speaker)| SpeakerStats {
            from,
            jitter: speaker.jitter.stats(),
        });
        stats.collect()
    }
}

impl Speaker {
    fn next_samples(&mut self) -> Option<Samples> {
        let decoded = match self.jitter.pop() {
            Pop::Play(frame) => self.decoder.decode(&frame.opus),
            Pop::Conceal => self.decoder.conceal(),
            Pop::Idle => return None,
        };
        // A frame that doesn't decode is as good as lost. If even concealing
        // fails, stay silent.
        decoded.or_else(|_| self.decoder.conceal()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{
        Encoder,
        tests::{rms, tone},
    };

    /// Speech of `len` frames, made of a tone at this volume.
    fn speech(len: usize, volume: f32) -> Vec<EncodedFrame> {
        let mut encoder = Encoder::new().unwrap();
        (0..len)
            .map(|n| EncodedFrame {
                seq: n as u32,
                end: n == len - 1,
                opus: encoder.encode(&tone(n).map(|s| s * volume)).unwrap(),
            })
            .collect()
    }

    /// Plays ten frames from each of these speakers, and returns the last.
    fn tenth_mix(speakers: &[Vec<EncodedFrame>]) -> Samples {
        let mut mixer = Mixer::default();
        for (from, frames) in speakers.iter().enumerate() {
            for frame in &frames[..10] {
                mixer.receive(from as u64, frame.clone()).unwrap();
            }
        }
        for _ in 0..9 {
            mixer.mix();
        }
        mixer.mix()
    }

    #[test]
    fn nobody_talking_is_silence() {
        assert_eq!(Mixer::default().mix(), [0.0; FRAME_SAMPLES]);
    }

    #[test]
    fn mixing_adds_speakers_together() {
        let one = tenth_mix(&[speech(20, 0.5)]);
        let other = tenth_mix(&[speech(20, 0.8)]);
        let both = tenth_mix(&[speech(20, 0.5), speech(20, 0.8)]);
        assert!(rms(&one) > 0.1);
        for i in 0..FRAME_SAMPLES {
            assert!((both[i] - (one[i] + other[i])).abs() < 1e-6);
        }
    }

    #[test]
    fn loud_mixes_are_clamped() {
        let mix = tenth_mix(&vec![speech(20, 1.5); 4]);
        assert!(mix.iter().all(|s| (-1.0..=1.0).contains(s)));
        assert!(mix.contains(&1.0) && mix.contains(&-1.0));
    }

    #[test]
    fn lost_frames_leave_no_holes() {
        let mut mixer = Mixer::default();
        let frames = speech(200, 1.0);
        let mut output = Vec::new();
        for frame in frames {
            let n = frame.seq;
            // Every tenth frame is lost, except the last.
            if n % 10 != 5 {
                mixer.receive(1, frame).unwrap();
            }
            output.push(mixer.mix());
        }
        for _ in 0..10 {
            output.push(mixer.mix());
        }

        // 200 frames in means 200 frames out, once it starts.
        let audible: Vec<usize> = (0..output.len())
            .filter(|&n| rms(&output[n]) > 0.05)
            .collect();
        let (first, last) = (audible[0], audible[audible.len() - 1]);
        assert_eq!(audible.len(), 200);
        assert_eq!(last - first + 1, 200);
        assert_eq!(mixer.stats()[0].jitter.lost, 20);
    }

    #[test]
    fn garbage_from_one_speaker_does_not_affect_another() {
        let mut mixer = Mixer::default();
        for frame in speech(10, 1.0) {
            let garbage = EncodedFrame {
                opus: vec![0xff; 7],
                ..frame.clone()
            };
            mixer.receive(1, garbage).unwrap();
            mixer.receive(2, frame).unwrap();
        }
        for _ in 0..9 {
            mixer.mix();
        }
        let expected = tenth_mix(&[speech(10, 1.0)]);
        assert_eq!(mixer.mix(), expected);
    }

    #[test]
    fn removed_speakers_stop_at_once() {
        let mut mixer = Mixer::default();
        for frame in speech(10, 1.0) {
            mixer.receive(1, frame).unwrap();
        }
        assert_ne!(mixer.mix(), [0.0; FRAME_SAMPLES]);
        mixer.remove(1);
        assert_eq!(mixer.mix(), [0.0; FRAME_SAMPLES]);
        assert!(mixer.stats().is_empty());
    }
}
