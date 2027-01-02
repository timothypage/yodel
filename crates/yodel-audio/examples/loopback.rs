//! Plays your microphone back to you through everything but the network. Wear
//! headphones, or it will howl.
//!
//! cargo run -p yodel-audio --example loopback -- --loss 5

use std::{
    sync::{atomic::Ordering::Relaxed, mpsc},
    time::{Duration, Instant},
};

use anyhow::Result;
use clap::Parser;
use yodel_audio::{AudioEngine, Encoder, FRAME_SAMPLES, Source};

const REPORT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Parser)]
struct Args {
    /// Percentage of frames to drop
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=100))]
    loss: u32,
    /// Play silence instead of the microphone, to check for glitches without headphones
    #[arg(long)]
    mute: bool,
    /// Stop after this many seconds instead of on Ctrl-C
    #[arg(long)]
    seconds: Option<u64>,
}

enum Event {
    Frame(yodel_audio::EncodedFrame),
    Talking(Source, bool),
    Failed(anyhow::Error),
}

fn main() -> Result<()> {
    let args = Args::parse();
    let silence = Encoder::new()?.encode(&[0.0; FRAME_SAMPLES])?;

    let (frames, events) = mpsc::channel();
    let (talking, errors) = (frames.clone(), frames.clone());
    let engine = AudioEngine::start(
        move |frame| drop(frames.send(Event::Frame(frame))),
        move |source, on| drop(talking.send(Event::Talking(source, on))),
        move |e| drop(errors.send(Event::Failed(e))),
    )?;
    engine.set_transmitting(true);
    println!("Playing your microphone back to you. Press Ctrl-C to stop.");

    let start = Instant::now();
    let mut next_report = REPORT_INTERVAL;
    let mut opus_bytes = 0;
    let mut random = 1u32;
    while args.seconds.is_none_or(|s| start.elapsed().as_secs() < s) {
        match events.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Frame(mut frame)) => {
                opus_bytes += frame.opus.len();
                if args.mute {
                    frame.opus.clone_from(&silence);
                }
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if (random >> 16) % 100 >= args.loss {
                    engine.receive(0, frame);
                }
            }
            // What comes back is the same a moment later.
            Ok(Event::Talking(Source::Microphone, on)) => {
                println!("{}", if on { "● talking" } else { "○ quiet" });
            }
            Ok(Event::Talking(Source::Speaker(_), _)) => {}
            Ok(Event::Failed(e)) => return Err(e),
            Err(_) => {} // nothing captured for a while
        }

        if start.elapsed() >= next_report {
            let kbps = opus_bytes as f32 * 8.0 / 1000.0 / REPORT_INTERVAL.as_secs_f32();
            let c = engine.counters();
            print!(
                "{:>4}s  {kbps:.1} kbps  overruns {}  underruns {}  xruns {}",
                next_report.as_secs(),
                c.overruns.load(Relaxed),
                c.underruns.load(Relaxed),
                c.xruns.load(Relaxed),
            );
            for s in engine.stats() {
                let j = s.jitter;
                print!(
                    "  |  received {}  lost {}  late {}  skipped {}  depth {}",
                    j.received, j.lost, j.late, j.skipped, j.depth
                );
            }
            println!();
            next_report += REPORT_INTERVAL;
            opus_bytes = 0;
        }
    }
    Ok(())
}
