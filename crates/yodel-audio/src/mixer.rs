//! The listening half: turns everyone's frames into one stream of samples.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    mem,
};

use anyhow::Result;

use crate::{
    EncodedFrame, FRAME_SAMPLES, SpeakerStats,
    codec::{Decoder, Samples},
    jitter::{JitterBuffer, Pop},
    talking::TalkDetector,
};

#[derive(Default)]
pub struct Mixer {
    speakers: BTreeMap<u64, Speaker>,
    deafened: bool,
    /// Who started or stopped talking, and hasn't been reported yet.
    changes: Vec<(u64, bool)>,
}

struct Speaker {
    jitter: JitterBuffer,
    decoder: Decoder,
    talking: TalkDetector,
}

impl Mixer {
    /// Adds a frame that just arrived. A speaker's first frame registers them.
    pub fn receive(&mut self, from: u64, frame: EncodedFrame) -> Result<()> {
        let speaker = match self.speakers.entry(from) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Speaker {
                jitter: JitterBuffer::default(),
                decoder: Decoder::new()?,
                talking: TalkDetector::default(),
            }),
        };
        speaker.jitter.push(frame);
        Ok(())
    }

    pub fn remove(&mut self, from: u64) {
        if let Some(mut speaker) = self.speakers.remove(&from) {
            let change = speaker.talking.stop();
            self.changes.extend(change.map(|talking| (from, talking)));
        }
    }

    pub fn remove_all(&mut self) {
        while let Some((&from, _)) = self.speakers.first_key_value() {
            self.remove(from);
        }
    }

    /// While deafened, everything goes on as usual, except that it can't be
    /// heard. So there is no old speech waiting afterwards.
    pub fn set_deafened(&mut self, deafened: bool) {
        self.deafened = deafened;
    }

    /// Returns who started (true) or stopped talking since the last call.
    pub fn take_changes(&mut self) -> Vec<(u64, bool)> {
        mem::take(&mut self.changes)
    }

    /// Produces the next 20 ms of playback.
    pub fn mix(&mut self) -> Samples {
        let mut mix = [0.0; FRAME_SAMPLES];
        for (&from, speaker) in &mut self.speakers {
            let samples = speaker.next_samples();
            let change = speaker.talking.hear(samples.as_ref());
            self.changes.extend(change.map(|talking| (from, talking)));
            if let Some(samples) = samples
                && !self.deafened
            {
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

    /// Mixes this many frames, and returns the last.
    fn mix(mixer: &mut Mixer, frames: usize) -> Samples {
        (0..frames).fold([0.0; FRAME_SAMPLES], |_, _| mixer.mix())
    }

    #[test]
    fn reports_who_is_talking() {
        let mut mixer = Mixer::default();
        // Speaker 2 has the mic on, but is silent.
        for (from, volume) in [(1, 1.0), (2, 0.0)] {
            for frame in speech(10, volume) {
                mixer.receive(from, frame).unwrap();
            }
        }
        mix(&mut mixer, 5);
        assert_eq!(mixer.take_changes(), [(1, true)]);
        mix(&mut mixer, 20);
        assert_eq!(mixer.take_changes(), []);
        mix(&mut mixer, 20);
        assert_eq!(mixer.take_changes(), [(1, false)]);
    }

    #[test]
    fn removing_a_speaker_ends_their_talking() {
        let mut mixer = Mixer::default();
        for from in [1, 2] {
            for frame in speech(10, 1.0) {
                mixer.receive(from, frame).unwrap();
            }
        }
        mix(&mut mixer, 5);
        assert_eq!(mixer.take_changes(), [(1, true), (2, true)]);
        mixer.remove(1);
        assert_eq!(mixer.take_changes(), [(1, false)]);
        mixer.remove_all();
        assert_eq!(mixer.take_changes(), [(2, false)]);
    }

    #[test]
    fn deafening_leaves_nothing_old_to_play() {
        let (mut deafened, mut normal) = (Mixer::default(), Mixer::default());
        deafened.set_deafened(true);
        for (n, frame) in speech(100, 1.0).into_iter().enumerate() {
            if n == 50 {
                assert_eq!(deafened.take_changes(), [(1, true)]);
                deafened.set_deafened(false);
            }
            deafened.receive(1, frame.clone()).unwrap();
            normal.receive(1, frame).unwrap();
            let (quiet, loud) = (deafened.mix(), normal.mix());
            if n < 50 {
                assert_eq!(quiet, [0.0; FRAME_SAMPLES]);
            } else {
                assert!(rms(&loud) > 0.1);
                assert_eq!(quiet, loud);
            }
        }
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
