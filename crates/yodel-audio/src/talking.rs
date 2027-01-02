//! Tells talking from silence. Frames are sent the whole time a mic is on, so
//! that frames arrive says nothing about whether anyone is talking.

use crate::codec::Samples;

/// Louder than this (RMS, about -40 dBFS) counts as talking. Ordinary speech into
/// a headset is around 0.05 to 0.2, and a quiet room is well below 0.005.
const THRESHOLD: f32 = 0.01;

/// Frames to wait (600 ms) after the last loud one, so that it doesn't flicker
/// between words or sentences. Only what is shown depends on this, not what is
/// sent or played.
const HOLD_FRAMES: u32 = 30;

/// Whether one person is talking.
#[derive(Default)]
pub struct TalkDetector {
    /// Zero when not talking.
    frames_left: u32,
}

impl TalkDetector {
    /// Takes the next 20 ms, or `None` if there is nothing to hear. Returns
    /// whether they are talking, if that has changed.
    pub fn hear(&mut self, samples: Option<&Samples>) -> Option<bool> {
        let was = self.is_talking();
        if samples.is_some_and(|samples| volume(samples) > THRESHOLD) {
            self.frames_left = HOLD_FRAMES;
        } else {
            self.frames_left = self.frames_left.saturating_sub(1);
        }
        (self.is_talking() != was).then_some(!was)
    }

    /// Ends any talking at once. Returns false if there was some.
    pub fn stop(&mut self) -> Option<bool> {
        let was = self.is_talking();
        self.frames_left = 0;
        was.then_some(false)
    }

    fn is_talking(&self) -> bool {
        self.frames_left > 0
    }
}

/// RMS around the average, because some microphones have a constant offset.
fn volume(samples: &Samples) -> f32 {
    let len = samples.len() as f32;
    let mean = samples.iter().sum::<f32>() / len;
    let squares: f32 = samples.iter().map(|s| (s - mean).powi(2)).sum();
    (squares / len).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FRAME_SAMPLES, codec::tests::tone};

    fn quiet() -> Samples {
        tone(0).map(|s| s * 0.005)
    }

    #[test]
    fn silence_is_not_talking() {
        let mut detector = TalkDetector::default();
        for samples in [[0.0; FRAME_SAMPLES], [0.3; FRAME_SAMPLES], quiet()] {
            assert_eq!(detector.hear(Some(&samples)), None);
        }
        assert_eq!(detector.hear(None), None);
        assert_eq!(detector.stop(), None);
    }

    #[test]
    fn short_gaps_do_not_flicker() {
        let mut detector = TalkDetector::default();
        assert_eq!(detector.hear(Some(&tone(0))), Some(true));
        for _ in 0..3 {
            for _ in 0..HOLD_FRAMES - 1 {
                assert_eq!(detector.hear(Some(&quiet())), None);
            }
            assert_eq!(detector.hear(Some(&tone(0))), None);
        }
    }

    /// Whether the silence is sent, or the frames just stop coming.
    #[test]
    fn talking_ends_600_ms_after_the_last_sound() {
        for silence in [Some(quiet()), None] {
            let mut detector = TalkDetector::default();
            detector.hear(Some(&tone(0)));
            for _ in 0..29 {
                assert_eq!(detector.hear(silence.as_ref()), None);
            }
            assert_eq!(detector.hear(silence.as_ref()), Some(false));
            assert_eq!(detector.hear(silence.as_ref()), None);
        }
    }

    #[test]
    fn stopping_ends_it_at_once() {
        let mut detector = TalkDetector::default();
        detector.hear(Some(&tone(0)));
        assert_eq!(detector.stop(), Some(false));
        assert_eq!(detector.hear(None), None);
        assert_eq!(detector.hear(Some(&tone(0))), Some(true));
    }
}
