//! The speaking half: turns microphone samples into frames to send.

use anyhow::Result;

use crate::{EncodedFrame, codec::Encoder, codec::Samples};

pub struct Sender {
    encoder: Encoder,
    next_seq: u32,
    mic: Mic,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mic {
    Off,
    On,
    /// Switched off, but the last frame is still to be sent.
    Ending,
}

impl Sender {
    /// The mic starts off.
    pub fn new() -> Result<Self> {
        Ok(Self {
            encoder: Encoder::new()?,
            next_seq: 0,
            mic: Mic::Off,
        })
    }

    /// Returns true if the mic was off and is now on. The caller should then
    /// discard any samples captured before this.
    pub fn set_transmitting(&mut self, on: bool) -> Result<bool> {
        let was = self.mic;
        self.mic = match (was, on) {
            (_, true) => Mic::On,
            (Mic::Off, false) => Mic::Off,
            (_, false) => Mic::Ending,
        };
        let came_on = was == Mic::Off && on;
        if came_on {
            self.encoder.reset()?;
        }
        Ok(came_on)
    }

    /// Takes the next 20 ms from the microphone. Returns a frame to send, or
    /// `None` if the mic is off.
    pub fn process(&mut self, samples: &Samples) -> Result<Option<EncodedFrame>> {
        if self.mic == Mic::Off {
            return Ok(None);
        }
        let frame = EncodedFrame {
            seq: self.next_seq,
            end: self.mic == Mic::Ending,
            opus: self.encoder.encode(samples)?,
        };
        self.next_seq = self.next_seq.wrapping_add(1); // after 2.7 years of talking
        if frame.end {
            self.mic = Mic::Off;
        }
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::tests::tone;

    /// The `(seq, end)` of the next frame, if one is sent.
    fn next(sender: &mut Sender) -> Option<(u32, bool)> {
        let frame = sender.process(&tone(0)).unwrap();
        frame.map(|f| (f.seq, f.end))
    }

    #[test]
    fn sends_only_while_the_mic_is_on() {
        let mut sender = Sender::new().unwrap();
        assert_eq!(next(&mut sender), None);

        assert!(sender.set_transmitting(true).unwrap());
        assert_eq!(next(&mut sender), Some((0, false)));
        assert_eq!(next(&mut sender), Some((1, false)));

        sender.set_transmitting(false).unwrap();
        assert_eq!(next(&mut sender), Some((2, true)));
        assert_eq!(next(&mut sender), None);

        // `seq` carries on where it left off.
        assert!(sender.set_transmitting(true).unwrap());
        assert_eq!(next(&mut sender), Some((3, false)));
    }

    #[test]
    fn repeating_the_current_state_changes_nothing() {
        let mut sender = Sender::new().unwrap();
        assert!(!sender.set_transmitting(false).unwrap());
        assert_eq!(next(&mut sender), None);
        sender.set_transmitting(true).unwrap();
        assert!(!sender.set_transmitting(true).unwrap());
        assert_eq!(next(&mut sender), Some((0, false)));
    }

    #[test]
    fn switching_back_on_before_the_last_frame_carries_on_talking() {
        let mut sender = Sender::new().unwrap();
        sender.set_transmitting(true).unwrap();
        sender.set_transmitting(false).unwrap();
        assert!(!sender.set_transmitting(true).unwrap());
        assert_eq!(next(&mut sender), Some((0, false)));
    }
}
