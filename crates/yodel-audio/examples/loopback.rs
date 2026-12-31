//! Plays your microphone back to you. Wear headphones, or it will howl.
//!
//! cargo run -p yodel-audio --example loopback

use std::{
    sync::atomic::Ordering::Relaxed,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use clap::Parser;
use yodel_audio::{Devices, FRAME_SAMPLES};

#[derive(Parser)]
struct Args {
    /// Play silence instead of the microphone, to check for glitches without headphones
    #[arg(long)]
    mute: bool,
    /// Stop after this many seconds instead of on Ctrl-C
    #[arg(long)]
    seconds: Option<u64>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let mut devices = Devices::open()?;
    println!("Playing your microphone back to you. Press Ctrl-C to stop.");

    let start = Instant::now();
    let mut next_report = Duration::from_secs(5);
    let mut peak = 0.0f32;
    let mut frame = [0.0; FRAME_SAMPLES];
    while args.seconds.is_none_or(|s| start.elapsed().as_secs() < s) {
        while devices.capture.pop_entire_slice(&mut frame).is_ok() {
            peak = frame.iter().fold(peak, |peak, s| peak.max(s.abs()));
            if args.mute {
                frame.fill(0.0);
            }
            // Anything that doesn't fit is lost, which only happens after a stall.
            let _ = devices.playback.push_partial_slice(&frame);
        }
        if let Ok(e) = devices.errors.try_recv() {
            return Err(e);
        }
        if start.elapsed() >= next_report {
            let c = &devices.counters;
            println!(
                "{:>4}s  mic peak {peak:.3}  overruns {}  underruns {}  xruns {}",
                next_report.as_secs(),
                c.overruns.load(Relaxed),
                c.underruns.load(Relaxed),
                c.xruns.load(Relaxed),
            );
            next_report += Duration::from_secs(5);
            peak = 0.0;
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
