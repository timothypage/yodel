use super::*;

fn frame(seq: u32) -> EncodedFrame {
    EncodedFrame {
        seq,
        end: false,
        opus: Vec::new(),
    }
}

fn end(seq: u32) -> EncodedFrame {
    EncodedFrame {
        end: true,
        ..frame(seq)
    }
}

fn play(seq: u32) -> Pop {
    Pop::Play(frame(seq))
}

fn buffer_with(seqs: impl IntoIterator<Item = u32>) -> JitterBuffer {
    let mut buffer = JitterBuffer::default();
    for seq in seqs {
        buffer.push(frame(seq));
    }
    buffer
}

/// Pops until the buffer is empty, expecting exactly these frames.
fn expect_plays(buffer: &mut JitterBuffer, seqs: impl IntoIterator<Item = u32>) {
    for seq in seqs {
        assert_eq!(buffer.pop(), play(seq));
    }
}

// One test per row of the behavior table in the design.

#[test]
fn starts_once_three_frames_are_waiting() {
    let mut buffer = JitterBuffer::default();
    assert_eq!(buffer.pop(), Pop::Idle);
    buffer.push(frame(7));
    buffer.push(frame(5));
    assert_eq!(buffer.pop(), Pop::Idle);
    buffer.push(frame(6));
    expect_plays(&mut buffer, [5, 6, 7]);
}

#[test]
fn starts_after_three_pops_with_fewer_frames() {
    let mut buffer = buffer_with([5]);
    for _ in 0..3 {
        assert_eq!(buffer.pop(), Pop::Idle);
    }
    assert_eq!(buffer.pop(), play(5));
}

#[test]
fn starts_at_once_if_speech_already_ended() {
    let mut buffer = buffer_with([5]);
    buffer.push(end(6));
    assert_eq!(buffer.pop(), play(5));
    assert_eq!(buffer.pop(), Pop::Play(end(6)));
    assert_eq!(buffer.pop(), Pop::Idle);
}

#[test]
fn conceals_a_lost_frame_and_moves_on() {
    let mut buffer = buffer_with([0, 1, 3, 4]);
    expect_plays(&mut buffer, [0, 1]);
    assert_eq!(buffer.pop(), Pop::Conceal);
    expect_plays(&mut buffer, [3, 4]);
    assert_eq!(buffer.stats().lost, 1);
}

#[test]
fn waits_for_late_frames_when_empty() {
    let mut buffer = buffer_with([0, 1, 2]);
    expect_plays(&mut buffer, [0, 1, 2]);
    assert_eq!(buffer.pop(), Pop::Conceal);
    assert_eq!(buffer.pop(), Pop::Conceal);
    buffer.push(frame(3));
    assert_eq!(buffer.pop(), play(3));
    let stats = buffer.stats();
    assert_eq!((stats.lost, stats.late), (0, 0));
}

#[test]
fn goes_idle_after_five_conceals_when_empty() {
    let mut buffer = buffer_with([0, 1, 2]);
    expect_plays(&mut buffer, [0, 1, 2]);
    for _ in 0..5 {
        assert_eq!(buffer.pop(), Pop::Conceal);
    }
    assert_eq!(buffer.pop(), Pop::Idle);

    // The next speech is buffered afresh.
    buffer.push(frame(4));
    assert_eq!(buffer.pop(), Pop::Idle);
    buffer.push(frame(5));
    buffer.push(frame(6));
    expect_plays(&mut buffer, [4, 5, 6]);
    assert_eq!(buffer.stats().lost, 1); // seq 3, perhaps the `end`
}

#[test]
fn buffers_again_after_the_end_frame() {
    let mut buffer = buffer_with([0, 1]);
    buffer.push(end(2));
    buffer.push(frame(3)); // the mic is already back on
    expect_plays(&mut buffer, [0, 1]);
    assert_eq!(buffer.pop(), Pop::Play(end(2)));
    assert_eq!(buffer.pop(), Pop::Idle);
    buffer.push(frame(4));
    buffer.push(frame(5));
    expect_plays(&mut buffer, [3, 4, 5]);
}

#[test]
fn drops_duplicates_and_frames_already_played() {
    let mut buffer = buffer_with([0, 1, 1, 2]);
    expect_plays(&mut buffer, [0, 1]);
    buffer.push(frame(0));
    buffer.push(frame(1));
    expect_plays(&mut buffer, [2]);
    assert_eq!(buffer.pop(), Pop::Conceal);
    let stats = buffer.stats();
    assert_eq!((stats.received, stats.late), (6, 2));
}

#[test]
fn drops_old_frames_across_a_pause() {
    let mut buffer = buffer_with([0, 1]);
    buffer.push(end(2));
    for _ in 0..3 {
        buffer.pop();
    }
    buffer.push(frame(1));
    buffer.push(end(2));
    for _ in 0..10 {
        assert_eq!(buffer.pop(), Pop::Idle);
    }
}

#[test]
fn skips_a_frame_after_two_seconds_of_high_depth() {
    let mut buffer = buffer_with(0..5);
    assert_eq!(buffer.pop(), play(0)); // starting up, so not counted
    for seq in 1..100 {
        buffer.push(frame(seq + 4));
        assert_eq!(buffer.pop(), play(seq));
    }
    buffer.push(frame(104));
    assert_eq!(buffer.pop(), play(101));
    let stats = buffer.stats();
    assert_eq!((stats.skipped, stats.lost, stats.depth), (1, 0, 3));
}

#[test]
fn does_not_skip_if_depth_dips() {
    let mut buffer = buffer_with(0..5);
    let mut arrived = 5;
    for seq in 0..500 {
        assert_eq!(buffer.pop(), play(seq));
        // One frame in 50 is a little late, so depth dips to 4 at that pop.
        let expected = if seq % 50 == 49 { seq + 5 } else { seq + 6 };
        while arrived < expected {
            buffer.push(frame(arrived));
            arrived += 1;
        }
    }
    assert_eq!(buffer.stats().skipped, 0);
}

#[test]
fn jumps_ahead_when_more_than_ten_frames_are_waiting() {
    let mut buffer = buffer_with(0..3);
    assert_eq!(buffer.pop(), play(0));
    for seq in 3..11 {
        buffer.push(frame(seq));
    }
    assert_eq!(buffer.stats().depth, 10);
    buffer.push(frame(11));
    let stats = buffer.stats();
    assert_eq!((stats.depth, stats.skipped, stats.lost), (3, 8, 0));
    expect_plays(&mut buffer, [9, 10, 11]);
}

// Beyond the table.

#[test]
fn a_huge_gap_does_not_mean_endless_concealing() {
    let mut buffer = buffer_with([0, 1, 2]);
    expect_plays(&mut buffer, [0, 1, 2]);
    buffer.push(frame(1_000_000));
    for _ in 0..5 {
        assert_eq!(buffer.pop(), Pop::Conceal);
    }
    assert_eq!(buffer.pop(), play(1_000_000));
}

#[test]
fn survives_the_highest_seq() {
    let mut buffer = buffer_with([u32::MAX - 1, u32::MAX, 0]);
    expect_plays(&mut buffer, [0]);
    for _ in 0..5 {
        assert_eq!(buffer.pop(), Pop::Conceal);
    }
    expect_plays(&mut buffer, [u32::MAX - 1, u32::MAX]);
    buffer.push(frame(u32::MAX));
    for _ in 0..5 {
        assert_eq!(buffer.pop(), Pop::Conceal);
    }
    assert_eq!(buffer.pop(), Pop::Idle);
}

/// A speaker, a network, and a listener, each with their own idea of time.
mod simulation {
    use super::*;

    /// Times are in microseconds.
    const FRAME: u64 = 20_000;
    const SECOND: u64 = 1_000_000;

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
        }

        /// xorshift64*
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) % n
        }

        fn chance(&mut self, percent: u64) -> bool {
            self.below(100) < percent
        }
    }

    struct Network {
        seed: u64,
        seconds: u64,
        /// How much faster the speaker's clock runs, in parts per million.
        drift_ppm: i64,
        loss_percent: u64,
        duplicate_percent: u64,
        /// Extra delay per frame, from zero up to this. Over 20 ms, frames
        /// overtake each other.
        jitter: u64,
        /// `(start, end)`: frames sent in between all arrive at `end`.
        stalls: Vec<(u64, u64)>,
        /// Every frame sent after `.0` takes `.1` longer.
        slowdown: (u64, u64),
        /// Send `end` and pause for a second this often, if not zero.
        pause_every: u64,
    }

    impl Default for Network {
        fn default() -> Self {
            Self {
                seed: 1,
                seconds: 60,
                drift_ppm: 0,
                loss_percent: 0,
                duplicate_percent: 0,
                jitter: 5_000,
                stalls: Vec::new(),
                slowdown: (u64::MAX, 0),
                pause_every: 0,
            }
        }
    }

    struct Played {
        at: u64,
        /// From being sent to being played, including 40 ms in the network.
        delay: u64,
    }

    struct Outcome {
        played: Vec<Played>,
        stats: JitterStats,
    }

    impl Outcome {
        fn max_delay(&self, from: u64, to: u64) -> u64 {
            let delays = self.played.iter().filter(|p| (from..to).contains(&p.at));
            delays.map(|p| p.delay).max().expect("nothing was played")
        }

        /// The longest silence between two played frames.
        fn longest_gap(&self) -> u64 {
            let gaps = self.played.windows(2).map(|w| w[1].at - w[0].at);
            gaps.max().unwrap()
        }
    }

    impl Network {
        /// Plays it all out, checking what must hold on any network.
        fn run(&self) -> Outcome {
            let mut rng = Rng::new(self.seed);
            let frame_time = (FRAME as i64 - FRAME as i64 * self.drift_ppm / 1_000_000) as u64;

            // (arrival time, frame), and when each `seq` was sent.
            let mut arrivals = Vec::new();
            let mut sent_at = Vec::new();
            let mut now = 0;
            let mut paused_at = 0;
            while now < self.seconds * SECOND {
                let pause = self.pause_every > 0 && now - paused_at >= self.pause_every;
                let seq = sent_at.len() as u32;
                sent_at.push(now);
                let frame = if pause { end(seq) } else { frame(seq) };

                let copies = 1 + u64::from(rng.chance(self.duplicate_percent));
                for _ in 0..copies {
                    let mut at = now + 40_000 + rng.below(self.jitter + 1);
                    if now >= self.slowdown.0 {
                        at += self.slowdown.1;
                    }
                    for &(from, to) in &self.stalls {
                        if (from..to).contains(&now) {
                            at = at.max(to);
                        }
                    }
                    if !rng.chance(self.loss_percent) {
                        arrivals.push((at, frame.clone()));
                    }
                }
                now += frame_time;
                if pause {
                    now += SECOND;
                    paused_at = now;
                }
            }
            arrivals.sort_by_key(|(at, _)| *at); // stable, so bursts stay in order

            let mut buffer = JitterBuffer::default();
            let mut arrivals = arrivals.into_iter().peekable();
            let mut played = Vec::new();
            let mut last_seq = None;
            // Off the speaker's beat, as real sound cards are.
            for at in (7_000..self.seconds * SECOND).step_by(FRAME as usize) {
                while let Some((_, frame)) = arrivals.next_if(|(t, _)| *t <= at) {
                    buffer.push(frame);
                    assert!(buffer.stats().depth <= MAX_DEPTH);
                }
                if let Pop::Play(frame) = buffer.pop() {
                    assert!(last_seq < Some(frame.seq), "went back to {}", frame.seq);
                    last_seq = Some(frame.seq);
                    let delay = at - sent_at[frame.seq as usize];
                    played.push(Played { at, delay });
                }
            }
            Outcome {
                played,
                stats: buffer.stats(),
            }
        }
    }

    #[test]
    fn a_good_network_is_flawless() {
        let outcome = Network::default().run();
        let stats = outcome.stats;
        assert_eq!((stats.lost, stats.late, stats.skipped), (0, 0, 0));
        assert_eq!(outcome.longest_gap(), FRAME);
        assert!(outcome.max_delay(0, u64::MAX) <= 130_000);
    }

    #[test]
    fn clock_drift_does_not_build_up_delay() {
        // Worse than real sound cards, to see many corrections.
        for drift_ppm in [-1000, -100, 100, 1000] {
            let outcome = Network {
                drift_ppm,
                seconds: 600,
                ..Network::default()
            }
            .run();
            assert!(outcome.max_delay(0, u64::MAX) <= 180_000, "{drift_ppm}");
            assert!(outcome.longest_gap() <= 2 * FRAME, "{drift_ppm}");
            // 1000 ppm is 30 frames in 10 minutes.
            assert!(outcome.stats.skipped <= 31, "{drift_ppm}");
            assert_eq!(outcome.stats.late, 0, "{drift_ppm}");
        }
    }

    #[test]
    fn speech_continues_when_the_network_slows_down_for_good() {
        for slower in [20_000, 60_000, 90_000, 300_000] {
            let outcome = Network {
                slowdown: (10 * SECOND, slower),
                ..Network::default()
            }
            .run();
            assert!(outcome.longest_gap() <= slower + 100_000, "{slower}");
            let end = outcome.max_delay(50 * SECOND, u64::MAX);
            assert!(end <= 150_000 + slower, "{slower}: {end}");
        }
    }

    #[test]
    fn delay_recovers_after_a_stall() {
        let normal = Network::default().run().max_delay(0, u64::MAX);
        for stall in (40_000..=2_000_000).step_by(20_000) {
            let back = 10 * SECOND + stall;
            let outcome = Network {
                stalls: vec![(10 * SECOND, back)],
                ..Network::default()
            }
            .run();
            assert!(outcome.longest_gap() <= stall + 150_000, "{stall}");
            // The slowest case is 10 waiting frames, skipped one per 2 s.
            let after = outcome.max_delay(back + 13 * SECOND, u64::MAX);
            assert!(after <= normal + 2 * FRAME, "{stall}: {after}");
        }
    }

    #[test]
    fn bad_networks_never_silence_a_speaker() {
        for seed in 1..=200 {
            let mut rng = Rng::new(seed + 1000);
            let stalls: Vec<_> = (0..5)
                .map(|i| {
                    let start = (10 + 20 * i) * SECOND;
                    (start, start + rng.below(3 * SECOND))
                })
                .collect();
            let outcome = Network {
                seed,
                seconds: 120,
                drift_ppm: rng.below(1001) as i64 - 500,
                loss_percent: rng.below(10),
                duplicate_percent: rng.below(5),
                jitter: rng.below(60_000),
                stalls,
                pause_every: if rng.chance(50) { 7 * SECOND } else { 0 },
                ..Network::default()
            }
            .run();
            // A stall of up to 3 s could meet a 1 s pause.
            assert!(outcome.longest_gap() <= 4_500_000, "seed {seed}");
            assert!(outcome.played.last().unwrap().at > 118 * SECOND);
            // 40 ms in the network, 60 of jitter, and a full buffer.
            let quiet = outcome.max_delay(105 * SECOND, u64::MAX);
            assert!(quiet <= 300_000, "seed {seed}: {quiet}");
        }
    }
}
