//! The default microphone and speakers, each connected to a ring buffer.
//!
//! The callbacks run on the sound card's schedule, and a late one is an audible
//! click. They only copy samples and bump counters: no locks, allocation,
//! logging, or I/O.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
    mpsc,
};

use anyhow::{Context, Result, anyhow};
use cpal::{
    BufferSize, ErrorKind, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{FRAME_SAMPLES, SAMPLE_RATE};

/// 10 ms per callback.
const BUFFER_SAMPLES: u32 = 480;

/// Room in each ring buffer. This only bounds how long our side may stall
/// before samples are lost; it adds no delay by itself.
const RING_SAMPLES: usize = 10 * FRAME_SAMPLES;

const CONFIG: StreamConfig = StreamConfig {
    channels: 1,
    sample_rate: SAMPLE_RATE,
    buffer_size: BufferSize::Fixed(BUFFER_SAMPLES),
};

/// What has happened since the devices were opened, glitches above all.
#[derive(Debug, Default)]
pub struct Counters {
    /// Capture callbacks that dropped samples because the ring was full.
    pub overruns: AtomicU64,
    /// Playback callbacks that played some silence because the ring ran empty.
    pub underruns: AtomicU64,
    /// Glitches reported by the sound system itself, in either direction.
    pub xruns: AtomicU64,
    /// Callbacks so far. A device whose count stops rising has died.
    pub(crate) captures: AtomicU64,
    pub(crate) playbacks: AtomicU64,
}

/// Both open devices. Audio runs until this is dropped.
pub struct Devices {
    /// Samples from the microphone.
    pub capture: Consumer<f32>,
    /// Samples for the speakers.
    pub playback: Producer<f32>,
    /// Failures that stopped a device after it was opened.
    pub errors: mpsc::Receiver<anyhow::Error>,
    pub counters: Arc<Counters>,
    // Dropping a stream stops it.
    _input: Stream,
    _output: Stream,
}

impl Devices {
    /// Opens the default devices and starts them. The playback ring begins with
    /// two frames of silence, giving the caller 40 ms to start filling it.
    pub fn open() -> Result<Self> {
        let host = cpal::default_host();
        let input = host
            .default_input_device()
            .context("no default microphone found")?;
        let output = host
            .default_output_device()
            .context("no default speakers found")?;

        let (mut capture_tx, capture) = RingBuffer::new(RING_SAMPLES);
        let (mut playback, mut playback_rx) = RingBuffer::new(RING_SAMPLES);
        playback
            .push_entire_slice(&[0.0; 2 * FRAME_SAMPLES])
            .expect("an empty ring has room for two frames");

        let counters = Arc::new(Counters::default());
        let (errors_tx, errors) = mpsc::channel();

        let c = counters.clone();
        let input_stream = input
            .build_input_stream(
                CONFIG,
                move |samples: &[f32], _| capture_callback(samples, &mut capture_tx, &c),
                error_callback(format!("microphone \"{input}\""), &counters, &errors_tx),
                None,
            )
            .with_context(|| refused("microphone", &input))?;
        let c = counters.clone();
        let output_stream = output
            .build_output_stream(
                CONFIG,
                move |out: &mut [f32], _| playback_callback(out, &mut playback_rx, &c),
                error_callback(format!("speakers \"{output}\""), &counters, &errors_tx),
                None,
            )
            .with_context(|| refused("speakers", &output))?;

        input_stream
            .play()
            .with_context(|| format!("failed to start microphone \"{input}\""))?;
        output_stream
            .play()
            .with_context(|| format!("failed to start speakers \"{output}\""))?;

        Ok(Self {
            capture,
            playback,
            errors,
            counters,
            _input: input_stream,
            _output: output_stream,
        })
    }
}

fn refused(kind: &str, device: &cpal::Device) -> String {
    format!(
        "{kind} \"{device}\" refused {SAMPLE_RATE} Hz, mono, f32, {BUFFER_SAMPLES}-sample buffers"
    )
}

/// `samples` can be any length, whatever buffer size we asked for.
fn capture_callback(samples: &[f32], ring: &mut Producer<f32>, counters: &Counters) {
    counters.captures.fetch_add(1, Relaxed);
    let (_, dropped) = ring.push_partial_slice(samples);
    if !dropped.is_empty() {
        counters.overruns.fetch_add(1, Relaxed);
    }
}

/// `out` can be any length, and may hold stale samples until we overwrite them.
fn playback_callback(out: &mut [f32], ring: &mut Consumer<f32>, counters: &Counters) {
    counters.playbacks.fetch_add(1, Relaxed);
    let (_, missing) = ring.pop_partial_slice(out);
    if !missing.is_empty() {
        missing.fill(0.0);
        counters.underruns.fetch_add(1, Relaxed);
    }
}

/// Counts glitches the stream recovers from, and reports everything else.
fn error_callback(
    device: String,
    counters: &Arc<Counters>,
    errors: &mpsc::Sender<anyhow::Error>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    let counters = counters.clone();
    let errors = errors.clone();
    move |e| match e.kind() {
        ErrorKind::Xrun => {
            counters.xruns.fetch_add(1, Relaxed);
        }
        // Still running: on another device, or without real-time priority.
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
        _ => {
            // Fails only if `Devices` is being dropped.
            let _ = errors.send(anyhow!(e).context(format!("{device} failed")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_fills_gaps_with_silence() {
        let counters = Counters::default();
        let (mut tx, mut rx) = RingBuffer::new(8);
        tx.push_entire_slice(&[0.1, 0.2, 0.3]).unwrap();

        let mut out = [9.0; 2];
        playback_callback(&mut out, &mut rx, &counters);
        assert_eq!(out, [0.1, 0.2]);
        assert_eq!(counters.underruns.load(Relaxed), 0);

        let mut out = [9.0; 4];
        playback_callback(&mut out, &mut rx, &counters);
        assert_eq!(out, [0.3, 0.0, 0.0, 0.0]);
        assert_eq!(counters.underruns.load(Relaxed), 1);
    }

    #[test]
    fn capture_drops_what_does_not_fit() {
        let counters = Counters::default();
        let (mut tx, mut rx) = RingBuffer::new(4);

        capture_callback(&[0.1, 0.2, 0.3], &mut tx, &counters);
        assert_eq!(counters.overruns.load(Relaxed), 0);
        capture_callback(&[0.4, 0.5, 0.6], &mut tx, &counters);
        assert_eq!(counters.overruns.load(Relaxed), 1);

        let mut kept = [0.0; 4];
        rx.pop_entire_slice(&mut kept).unwrap();
        assert_eq!(kept, [0.1, 0.2, 0.3, 0.4]);
    }
}
