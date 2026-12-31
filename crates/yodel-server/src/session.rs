//! The life of one client connection.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use quinn::{Connection, Incoming, RecvStream, SendStream, VarInt};
use tokio::{sync::mpsc, time::timeout};
use tracing::{debug, info};
use yodel_proto::{ClientMsg, PROTO_VERSION, ServerMsg, read_msg, validate_nickname, write_msg};

use crate::state::{Joined, ServerState};

/// How long a client has to open the control stream and send `Hello`.
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to wait for a client to acknowledge a `Rejected` before closing.
const REJECT_TIMEOUT: Duration = Duration::from_secs(5);

/// QUIC application close codes.
const CLOSE_REJECTED: VarInt = VarInt::from_u32(1);
const CLOSE_PROTOCOL_ERROR: VarInt = VarInt::from_u32(2);

pub async fn handle(incoming: Incoming, state: Arc<Mutex<ServerState>>) -> Result<()> {
    let connection = incoming.await.context("QUIC handshake failed")?;
    debug!("connected");

    let hello = timeout(HELLO_TIMEOUT, receive_hello(&connection))
        .await
        .unwrap_or_else(|_| bail!("no Hello within {HELLO_TIMEOUT:?}"));
    // `_recv` is unused for now, but dropping it would tell the client to stop
    // sending.
    let (send, _recv, hello) = match hello {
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
        users,
        outgoing,
    } = state.lock().unwrap().join(nickname.clone());
    info!(user_id, nickname, "joined");

    let welcome = ServerMsg::Welcome { user_id, users };
    let result = tokio::select! {
        result = write_loop(send, welcome, outgoing) => result,
        reason = connection.closed() => {
            debug!("connection ended: {reason}");
            Ok(())
        }
    };

    state.lock().unwrap().leave(user_id);
    info!(user_id, nickname, "left");
    result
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
    bail!("client is too slow: its outgoing queue filled up")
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
