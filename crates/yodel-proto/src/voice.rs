//! Voice travels in QUIC datagrams, apart from the control stream. Each datagram
//! is one of these structs. A datagram already has boundaries, so there is no
//! length prefix.
//!
//! As in `messages`, field order is part of the protocol.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

/// Largest encoded audio in one frame. Keeps every datagram well inside one QUIC
/// packet. Normal frames are around 80 bytes.
pub const MAX_OPUS_BYTES: usize = 500;

/// What both sides should set QUIC's datagram send buffer to. When it is full,
/// the oldest datagrams are dropped. The default would hold minutes of speech,
/// so someone on a slow network would hear everyone further and further behind.
/// This holds well under a second of one speaker.
pub const DATAGRAM_SEND_BUFFER_BYTES: usize = 4 * 1024;

/// Client → server. 20 ms of speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceFrame<'a> {
    /// Goes up by one per frame sent, for the whole session. Pauses don't
    /// advance or reset it.
    pub seq: u32,
    /// Last frame before the mic went off.
    pub end: bool,
    pub opus: &'a [u8],
}

/// Server → client. The server adds `from`, so nobody can speak as someone else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayedVoice<'a> {
    pub from: u64,
    #[serde(borrow)]
    pub frame: VoiceFrame<'a>,
}

impl<'a> VoiceFrame<'a> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check_size()?;
        encode(self)
    }

    /// Decodes a whole datagram. The result borrows from it.
    pub fn decode(datagram: &'a [u8]) -> Result<Self> {
        let frame: Self = decode(datagram)?;
        frame.check_size()?;
        Ok(frame)
    }

    fn check_size(&self) -> Result<()> {
        let len = self.opus.len();
        ensure!(
            len <= MAX_OPUS_BYTES,
            "voice frame is too large: {len} bytes (max {MAX_OPUS_BYTES})"
        );
        Ok(())
    }
}

impl<'a> RelayedVoice<'a> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.frame.check_size()?;
        encode(self)
    }

    /// Decodes a whole datagram. The result borrows from it.
    pub fn decode(datagram: &'a [u8]) -> Result<Self> {
        let voice: Self = decode(datagram)?;
        voice.frame.check_size()?;
        Ok(voice)
    }
}

fn encode(msg: &impl Serialize) -> Result<Vec<u8>> {
    postcard::to_stdvec(msg).context("failed to encode voice")
}

fn decode<'a, T: Deserialize<'a>>(datagram: &'a [u8]) -> Result<T> {
    let (msg, rest) = postcard::take_from_bytes(datagram).context("failed to decode voice")?;
    ensure!(rest.is_empty(), "voice datagram has extra bytes");
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relayed(opus: &[u8]) -> RelayedVoice<'_> {
        RelayedVoice {
            from: 7,
            frame: VoiceFrame {
                seq: 300,
                end: true,
                opus,
            },
        }
    }

    #[test]
    fn round_trips() {
        for opus in [&[][..], &[1, 2, 3], &[0xff; MAX_OPUS_BYTES]] {
            let voice = relayed(opus);
            let bytes = voice.encode().unwrap();
            assert_eq!(RelayedVoice::decode(&bytes).unwrap(), voice);
            let bytes = voice.frame.encode().unwrap();
            assert_eq!(VoiceFrame::decode(&bytes).unwrap(), voice.frame);
        }
    }

    /// The bytes on the wire must not change without a new `PROTO_VERSION`.
    #[test]
    fn wire_format_is_stable() {
        let bytes = relayed(&[0xaa, 0xbb]).encode().unwrap();
        // from, seq (300 as a varint), end, length, data
        assert_eq!(bytes, [7, 0xac, 0x02, 1, 2, 0xaa, 0xbb]);
    }

    #[test]
    fn rejects_every_truncation_and_extra_bytes() {
        let voice = relayed(&[1, 2, 3]);
        let mut relayed = voice.encode().unwrap();
        let mut frame = voice.frame.encode().unwrap();
        for len in 0..relayed.len() {
            assert!(RelayedVoice::decode(&relayed[..len]).is_err(), "{len}");
        }
        for len in 0..frame.len() {
            assert!(VoiceFrame::decode(&frame[..len]).is_err(), "{len}");
        }
        relayed.push(0);
        frame.push(0);
        assert!(RelayedVoice::decode(&relayed).is_err());
        assert!(VoiceFrame::decode(&frame).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(VoiceFrame::decode(&[0xff; 64]).is_err());
        assert!(RelayedVoice::decode(&[0xff; 64]).is_err());
        // Neither true nor false.
        assert!(VoiceFrame::decode(&[0, 2, 0]).is_err());
    }

    #[test]
    fn rejects_oversized_audio() {
        let opus = [0; MAX_OPUS_BYTES + 1];
        let voice = relayed(&opus);
        assert!(voice.encode().is_err());
        assert!(voice.frame.encode().is_err());
        // As sent by a client that doesn't check.
        assert!(RelayedVoice::decode(&encode(&voice).unwrap()).is_err());
        assert!(VoiceFrame::decode(&encode(&voice.frame).unwrap()).is_err());
    }

    /// QUIC guarantees room for only a little over 1,000 bytes.
    #[test]
    fn the_largest_datagram_fits_in_a_packet() {
        let largest = RelayedVoice {
            from: u64::MAX,
            frame: VoiceFrame {
                seq: u32::MAX,
                end: true,
                opus: &[0xff; MAX_OPUS_BYTES],
            },
        };
        assert!(largest.encode().unwrap().len() < 1000);
    }
}
