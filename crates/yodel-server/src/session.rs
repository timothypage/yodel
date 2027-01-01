//! The life of one client connection.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use quinn::{Connection, Incoming, RecvStream, SendStream, VarInt};
use tokio::{sync::mpsc, time::timeout};
use tracing::{debug, info};
use yodel_proto::{
    ClientMsg, LOBBY_ID, MAX_CHAT_BYTES, PROTO_VERSION, ServerMsg, VoiceFrame, read_msg,
    validate_nickname, write_msg,
};

use crate::state::{Joined, ServerState};

/// How long a client has to open the control stream and send `Hello`.
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to wait for a client to acknowledge a `Rejected` before closing.
const REJECT_TIMEOUT: Duration = Duration::from_secs(5);

/// QUIC application close codes. `state` and the crate root define others.
const CLOSE_NORMAL: VarInt = VarInt::from_u32(0);
const CLOSE_REJECTED: VarInt = VarInt::from_u32(1);
const CLOSE_PROTOCOL_ERROR: VarInt = VarInt::from_u32(2);

pub async fn handle(incoming: Incoming, state: Arc<Mutex<ServerState>>) -> Result<()> {
    let connection = incoming.await.context("QUIC handshake failed")?;
    debug!("connected");

    let hello = timeout(HELLO_TIMEOUT, receive_hello(&connection))
        .await
        .unwrap_or_else(|_| bail!("no Hello within {HELLO_TIMEOUT:?}"));
    let (send, recv, hello) = match hello {
        Ok(hello) => hello,
        Err(e) => {
            connection.close(CLOSE_PROTOCOL_ERROR, b"expected Hello");
            return Err(e);
        }
    };

    let nickname = match check_hello(&hello) {
        Ok(nickname) => nickname,
        Err(e) => {
            info!("rejected: {e}");
            return reject(&connection, send, e.to_string()).await;
        }
    };

    let Joined {
        user_id,
        nickname,
        users,
        channels,
        outgoing,
    } = state.lock().unwrap().join(nickname, connection.clone());
    info!(user_id, nickname, "joined");

    let welcome = ServerMsg::Welcome {
        user_id,
        users,
        channels,
    };
    let result = tokio::select! {
        // Checked first, so that an ordinary disconnect isn't reported as a
        // failed read or write.
        biased;
        reason = connection.closed() => {
            debug!("connection ended: {reason}");
            Ok(())
        }
        result = read_loop(recv, &state, user_id) => result,
        result = voice_loop(&connection, &state, user_id) => result,
        result = write_loop(send, welcome, outgoing) => result,
    };

    state.lock().unwrap().leave(user_id);
    info!(user_id, nickname, "left");
    match &result {
        Ok(()) => connection.close(CLOSE_NORMAL, b""),
        Err(e) => connection.close(CLOSE_PROTOCOL_ERROR, e.to_string().as_bytes()),
    }
    result
}

/// Handles messages from the client until it finishes the stream.
async fn read_loop(mut recv: RecvStream, state: &Mutex<ServerState>, user_id: u64) -> Result<()> {
    while let Some(msg) = read_msg(&mut recv).await? {
        match msg {
            ClientMsg::Chat { channel_id, text } => {
                ensure!(channel_id == LOBBY_ID, "unknown channel");
                ensure!(text.len() <= MAX_CHAT_BYTES, "chat message is too long");
                if !text.trim().is_empty() {
                    state.lock().unwrap().chat(user_id, channel_id, text);
                }
            }
            // These arrive in the next steps of v2.
            ClientMsg::Join { .. }
            | ClientMsg::CreateChannel { .. }
            | ClientMsg::GetHistory { .. } => {
                let reason = "this server doesn't support that yet".to_string();
                let error = ServerMsg::Error { reason };
                state.lock().unwrap().send_to(user_id, error);
            }
            ClientMsg::Hello { .. } => bail!("unexpected second Hello"),
        }
    }
    Ok(())
}

/// Relays voice from the client until the connection ends.
async fn voice_loop(
    connection: &Connection,
    state: &Mutex<ServerState>,
    user_id: u64,
) -> Result<()> {
    while let Ok(datagram) = connection.read_datagram().await {
        let frame = VoiceFrame::decode(&datagram)?;
        state.lock().unwrap().voice(user_id, frame)?;
    }
    Ok(())
}

/// Sends `Welcome`, then everything queued for this client. Broadcasts that
/// arrive in the meantime wait in the queue, so `Welcome` is always first.
async fn write_loop(
    mut send: SendStream,
    welcome: ServerMsg,
    mut outgoing: mpsc::Receiver<ServerMsg>,
) -> Result<()> {
    write_msg(&mut send, &welcome).await?;
    while let Some(msg) = outgoing.recv().await {
        write_msg(&mut send, &msg).await?;
    }
    Ok(())
}

struct Hello {
    proto_version: u16,
    nickname: String,
}

async fn receive_hello(connection: &Connection) -> Result<(SendStream, RecvStream, Hello)> {
    let (send, mut recv) = connection
        .accept_bi()
        .await
        .context("no control stream opened")?;
    match read_msg(&mut recv).await? {
        Some(ClientMsg::Hello {
            proto_version,
            nickname,
        }) => Ok((
            send,
            recv,
            Hello {
                proto_version,
                nickname,
            },
        )),
        Some(_) => bail!("first message was not Hello"),
        None => bail!("control stream ended before Hello"),
    }
}

/// Returns the cleaned-up nickname. Errors are shown to the user.
fn check_hello(hello: &Hello) -> Result<String> {
    if hello.proto_version != PROTO_VERSION {
        bail!(
            "protocol version mismatch: server uses {PROTO_VERSION}, client uses {}",
            hello.proto_version
        );
    }
    Ok(validate_nickname(&hello.nickname)?.to_string())
}

async fn reject(connection: &Connection, mut send: SendStream, reason: String) -> Result<()> {
    write_msg(&mut send, &ServerMsg::Rejected { reason }).await?;
    send.finish()?;
    // Closing discards data still in flight, so wait until the client has
    // acknowledged everything. Close regardless if it never does.
    let _ = timeout(REJECT_TIMEOUT, send.stopped()).await;
    connection.close(CLOSE_REJECTED, b"rejected");
    Ok(())
}
