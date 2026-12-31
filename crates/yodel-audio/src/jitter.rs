//! Smooths out the network for one speaker. Frames arrive early, late, out of
//! order, or never; playback needs exactly one every 20 ms.
//!
//! This is plain data with no clock: `pop` is called once per 20 ms of
//! playback, and that is the only sense of time here.

use std::{collections::BTreeMap, mem};

use crate::EncodedFrame;

/// Frames to gather before starting to play, and to keep when jumping ahead.
const TARGET_DEPTH: usize = 3;

/// Pops to wait for `TARGET_DEPTH` frames before starting with what we have.
const MAX_START_WAIT: u32 = 3;

/// Conceals in a row before giving up on the missing audio. Opus has faded to
/// silence by about then anyway.
const MAX_CONCEALS: u32 = 5;

/// If at least `HIGH_DEPTH` frames were waiting at each of the last
/// `HIGH_POPS` pops (2 s), we are carrying more delay than we need.
const HIGH_DEPTH: usize = 5;
const HIGH_POPS: u32 = 100;

/// Any more frames than this and we jump ahead at once.
const MAX_DEPTH: usize = 10;

/// What to play for the next 20 ms.
#[derive(Debug, PartialEq, Eq)]
pub enum Pop {
    Play(EncodedFrame),
    /// Cover for a frame that is missing.
    Conceal,
    /// The speaker isn't talking.
    Idle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JitterStats {
    /// Frames that arrived, including any we then dropped.
    pub received: u64,
    /// Frames that weren't here when their turn came.
    pub lost: u64,
    /// Frames that arrived after their turn. These also count as lost, unless
    /// they are duplicates.
    pub late: u64,
    /// Frames thrown away to win back delay.
    pub skipped: u64,
    /// Frames waiting right now.
    pub depth: usize,
}

#[derive(Default)]
pub struct JitterBuffer {
    /// Waiting frames by `seq`. Never holds any before `next`.
    queue: BTreeMap<u64, EncodedFrame>,
    /// The `seq` to play next. Zero until something has played. Wider than the
    /// wire's `u32` so that stepping past the last one can't overflow.
    next: u64,
    state: State,
    stats: JitterStats,
}

#[derive(Default)]
enum State {
    /// Not talking. The queue is empty.
    #[default]
    Idle,
    /// Gathering frames before starting. The queue is not empty.
    Buffering { waited: u32 },
    Playing {
        /// Conceals since the last played frame.
        conceals: u32,
        /// Pops in a row that found `HIGH_DEPTH` frames waiting.
        high_pops: u32,
    },
}

impl JitterBuffer {
    /// Adds a frame that just arrived.
    pub fn push(&mut self, frame: EncodedFrame) {
        self.stats.received += 1;
        let seq = u64::from(frame.seq);
        if seq < self.next {
            self.stats.late += 1;
            return;
        }
        self.queue.entry(seq).or_insert(frame);

        if let State::Idle = self.state {
            self.state = State::Buffering { waited: 0 };
        }
        // Checked here rather than in `pop`, so that the queue stays bounded
        // even if playback stops.
        if self.queue.len() > MAX_DEPTH {
            let (&seq, _) = self
                .queue
                .iter()
                .nth_back(TARGET_DEPTH - 1)
                .expect("the queue is longer than the target");
            self.advance_to(seq);
        }
    }

    /// Takes the next 20 ms.
    pub fn pop(&mut self) -> Pop {
        match &mut self.state {
            State::Idle => return Pop::Idle,
            State::Buffering { waited } => {
                let ready = self.queue.len() >= TARGET_DEPTH
                    || *waited >= MAX_START_WAIT
                    || self.queue.values().any(|frame| frame.end);
                if !ready {
                    *waited += 1;
                    return Pop::Idle;
                }
                self.state = State::Playing {
                    conceals: 0,
                    high_pops: 0,
                };
                self.advance_to_first();
            }
            State::Playing { high_pops, .. } => {
                if self.queue.len() < HIGH_DEPTH {
                    *high_pops = 0;
                } else {
                    *high_pops += 1;
                    if *high_pops == HIGH_POPS {
                        *high_pops = 0;
                        self.advance_to(self.next + 1);
                    }
                }
            }
        }
        self.play_next()
    }

    pub fn stats(&self) -> JitterStats {
        JitterStats {
            depth: self.queue.len(),
            ..self.stats
        }
    }

    fn play_next(&mut self) -> Pop {
        let State::Playing { conceals, .. } = &mut self.state else {
            unreachable!("only called while playing");
        };

        if !self.queue.contains_key(&self.next) {
            if *conceals < MAX_CONCEALS {
                *conceals += 1;
                // If later frames are here, this one was lost: move on. If there
                // are none it may just be late, so keep waiting for it. Moving on
                // then would make every later frame "too late" once the network
                // slows down for good.
                if !self.queue.is_empty() {
                    self.advance_to(self.next + 1);
                }
                return Pop::Conceal;
            }
            if self.queue.is_empty() {
                self.state = State::Idle;
                return Pop::Idle;
            }
            // An honest sender never leaves a gap this long.
            self.advance_to_first();
        }

        let frame = self.queue.remove(&self.next).expect("checked above");
        self.next += 1;
        self.state = match (frame.end, self.queue.is_empty()) {
            (true, true) => State::Idle,
            (true, false) => State::Buffering { waited: 0 },
            (false, _) => {
                let State::Playing { high_pops, .. } = self.state else {
                    unreachable!("still playing");
                };
                State::Playing {
                    conceals: 0,
                    high_pops,
                }
            }
        };
        Pop::Play(frame)
    }

    /// Moves on to the first waiting frame.
    fn advance_to_first(&mut self) {
        if let Some((&seq, _)) = self.queue.first_key_value() {
            self.advance_to(seq);
        }
    }

    /// Moves on to `seq`, dropping any waiting frames before it.
    fn advance_to(&mut self, seq: u64) {
        let rest = self.queue.split_off(&seq);
        let dropped = mem::replace(&mut self.queue, rest).len() as u64;
        self.stats.skipped += dropped;
        // Until something has played, earlier frames may be from before we joined.
        if self.next > 0 {
            self.stats.lost += seq - self.next - dropped;
        }
        self.next = seq;
    }
}

#[cfg(test)]
mod tests;
