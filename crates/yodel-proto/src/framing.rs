//! Each frame is a `u32` little-endian body length, then a postcard body.

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest allowed frame body in bytes, not counting the length prefix.
pub const MAX_FRAME_SIZE: usize = 64 * 1024;

const LEN_SIZE: usize = size_of::<u32>();

/// Writes one message as a frame. An oversized message is an error, and
/// nothing is written.
pub async fn write_msg<W, T>(w: &mut W, msg: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    // Reserve room for the length, encode after it, then fill the length in.
    // This sends the whole frame in one write.
    let mut frame =
        postcard::to_extend(msg, vec![0; LEN_SIZE]).context("failed to encode message")?;
    let len = frame.len() - LEN_SIZE;
    ensure!(
        len <= MAX_FRAME_SIZE,
        "message is too large: {len} bytes (max {MAX_FRAME_SIZE})"
    );
    frame[..LEN_SIZE].copy_from_slice(&(len as u32).to_le_bytes());

    w.write_all(&frame).await.context("failed to write frame")?;
    w.flush().await.context("failed to flush frame")?;
    Ok(())
}

/// Reads one message. `Ok(None)` means the peer finished the stream cleanly,
/// between frames. After an error the stream position is unknown, so the
/// stream should be abandoned.
///
/// Not cancellation-safe: dropping the future midway loses the bytes already
/// read. Don't use it directly as a `tokio::select!` branch in a loop.
pub async fn read_msg<R, T>(r: &mut R) -> Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    // `read_exact` can't tell "no bytes at all" from "half a length prefix",
    // so read the prefix by hand.
    let mut len_buf = [0; LEN_SIZE];
    let mut filled = 0;
    while filled < LEN_SIZE {
        match r.read(&mut len_buf[filled..]).await {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => bail!("stream ended inside a frame length"),
            Ok(n) => filled += n,
            Err(e) => return Err(e).context("failed to read frame length"),
        }
    }

    // Check before allocating: the length is untrusted.
    let len = u32::from_le_bytes(len_buf) as usize;
    ensure!(
        len <= MAX_FRAME_SIZE,
        "frame is too large: {len} bytes (max {MAX_FRAME_SIZE})"
    );

    let mut body = vec![0; len];
    r.read_exact(&mut body)
        .await
        .context("failed to read frame body")?;

    // `from_bytes` ignores trailing bytes. That is deliberate: it lets us read
    // the version from a future `Hello` that has gained extra fields.
    let msg = postcard::from_bytes(&body).context("failed to decode message")?;
    Ok(Some(msg))
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;

    use super::*;
    use crate::{Channel, ClientMsg, Message, ServerMsg, User};

    async fn encode<T: Serialize>(msg: &T) -> Vec<u8> {
        let mut buf = Vec::new();
        write_msg(&mut buf, msg).await.unwrap();
        buf
    }

    async fn decode<T: DeserializeOwned>(mut bytes: &[u8]) -> Result<Option<T>> {
        read_msg(&mut bytes).await
    }

    async fn assert_round_trips<T>(msgs: &[T])
    where
        T: Serialize + DeserializeOwned + PartialEq + Debug,
    {
        // All messages share one buffer, so this also covers back-to-back frames.
        let mut buf = Vec::new();
        for msg in msgs {
            write_msg(&mut buf, msg).await.unwrap();
        }
        let mut reader = buf.as_slice();
        for msg in msgs {
            assert_eq!(
                read_msg::<_, T>(&mut reader).await.unwrap().as_ref(),
                Some(msg)
            );
        }
        assert_eq!(read_msg::<_, T>(&mut reader).await.unwrap(), None);
    }

    fn hello() -> ClientMsg {
        ClientMsg::Hello {
            proto_version: 7,
            nickname: "tim".into(),
        }
    }

    fn chat_of_len(len: usize) -> ClientMsg {
        ClientMsg::Chat {
            channel_id: 1,
            text: "x".repeat(len),
        }
    }

    #[tokio::test]
    async fn client_messages_round_trip() {
        assert_round_trips(&[
            hello(),
            ClientMsg::Chat {
                channel_id: u64::MAX,
                text: "héllo 🎶".into(),
            },
            chat_of_len(0),
            ClientMsg::Join { channel_id: 2 },
            ClientMsg::CreateChannel {
                name: "chess".into(),
            },
            ClientMsg::GetHistory {
                channel_id: 2,
                before: None,
                limit: 20,
            },
            ClientMsg::GetHistory {
                channel_id: 2,
                before: Some(u64::MAX),
                limit: u16::MAX,
            },
        ])
        .await;
    }

    #[tokio::test]
    async fn server_messages_round_trip() {
        let user = User {
            id: u64::MAX,
            nickname: "nova".into(),
            channel_id: 1,
        };
        let channel = Channel {
            id: 2,
            name: "chess".into(),
        };
        let message = Message {
            id: 9,
            channel_id: 2,
            author: "nova".into(),
            text: "hi".into(),
            ts_unix_ms: 1_700_000_000_000,
        };
        assert_round_trips(&[
            ServerMsg::Welcome {
                user_id: u64::MAX,
                users: vec![user.clone()],
                channels: vec![channel.clone()],
            },
            ServerMsg::Rejected {
                reason: "nope".into(),
            },
            ServerMsg::Chat {
                message: message.clone(),
            },
            ServerMsg::UserJoined { user },
            ServerMsg::UserLeft { user_id: 1 },
            ServerMsg::UserMoved {
                user_id: 1,
                channel_id: 2,
            },
            ServerMsg::ChannelCreated { channel },
            ServerMsg::History {
                channel_id: 2,
                messages: vec![message.clone(), message],
                more: true,
            },
            ServerMsg::Error {
                reason: "nope".into(),
            },
        ])
        .await;
    }

    /// Pins the exact bytes, because every version must be able to read `Hello`.
    #[tokio::test]
    async fn hello_wire_format_is_stable() {
        let expected = [6, 0, 0, 0, 0, 7, 3, b't', b'i', b'm'];
        assert_eq!(encode(&hello()).await, expected);
    }

    /// Likewise, every version must be able to read why it was rejected.
    #[tokio::test]
    async fn rejected_wire_format_is_stable() {
        let rejected = ServerMsg::Rejected {
            reason: "nope".into(),
        };
        let expected = [6, 0, 0, 0, 1, 4, b'n', b'o', b'p', b'e'];
        assert_eq!(encode(&rejected).await, expected);
    }

    #[tokio::test]
    async fn hello_with_extra_fields_still_decodes() {
        let mut frame = encode(&hello()).await;
        frame.extend([1, 2, 3]);
        frame[0] += 3;
        assert_eq!(decode(&frame).await.unwrap(), Some(hello()));
    }

    #[tokio::test]
    async fn frame_split_across_reads() {
        // A 1-byte pipe forces every read and write to be partial.
        let (mut tx, mut rx) = tokio::io::duplex(1);
        let msg = hello();
        let (written, read) = tokio::join!(write_msg(&mut tx, &msg), read_msg(&mut rx));
        written.unwrap();
        assert_eq!(read.unwrap(), Some(hello()));
    }

    #[tokio::test]
    async fn truncated_frame_is_an_error_at_every_cut() {
        let frame = encode(&hello()).await;
        for cut in 1..frame.len() {
            assert!(
                decode::<ClientMsg>(&frame[..cut]).await.is_err(),
                "cut at {cut}"
            );
        }
    }

    #[tokio::test]
    async fn oversized_length_is_rejected_without_reading_the_body() {
        for len in [MAX_FRAME_SIZE as u32 + 1, u32::MAX] {
            let err = decode::<ClientMsg>(&len.to_le_bytes()).await.unwrap_err();
            assert!(err.to_string().contains("too large"), "{err}");
        }
    }

    #[tokio::test]
    async fn size_limit_is_exact_when_writing() {
        // Chat overhead at this size: 1 byte variant + 1 byte channel + 3 byte
        // string length.
        let largest = chat_of_len(MAX_FRAME_SIZE - 5);
        let frame = encode(&largest).await;
        assert_eq!(frame.len(), LEN_SIZE + MAX_FRAME_SIZE);
        assert_eq!(decode(&frame).await.unwrap(), Some(largest));

        let mut buf = Vec::new();
        let too_big = chat_of_len(MAX_FRAME_SIZE - 4);
        assert!(write_msg(&mut buf, &too_big).await.is_err());
        assert!(buf.is_empty());
    }

    #[tokio::test]
    async fn garbage_bodies_are_errors() {
        let bodies: [&[u8]; 4] = [
            &[],                    // no variant
            &[99],                  // unknown variant
            &[1, 1, 200, 1, b'x'],  // string length runs past the end
            &[1, 1, 2, 0xff, 0xff], // invalid UTF-8
        ];
        for body in bodies {
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend(body);
            assert!(decode::<ClientMsg>(&frame).await.is_err(), "{body:?}");
        }
    }
}
