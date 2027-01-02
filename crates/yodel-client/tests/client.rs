//! Runs the client against an in-process server, without voice.

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use quinn::{Endpoint, crypto::rustls::QuicServerConfig};
use tempfile::TempDir;
use tokio::{sync::oneshot, time::timeout};
use yodel_client::{Client, Connected, Event, Events, MicState, ServerAddr};
use yodel_proto::{Channel, ClientMsg, LOBBY_ID, ServerMsg, User, read_msg, write_msg};
use yodel_server::Server;

/// Comfortably below the 15s idle timeout, so passing means a real goodbye.
const PROMPT: Duration = Duration::from_secs(4);

/// Runs until the sender is used or dropped.
fn start_server() -> (ServerAddr, oneshot::Sender<()>) {
    let data_dir = TempDir::new().unwrap();
    let server = Server::bind((Ipv4Addr::LOCALHOST, 0).into(), data_dir.path()).unwrap();
    let addr = server.local_addr().unwrap().to_string().parse().unwrap();
    let (stop, stopped) = oneshot::channel();
    tokio::spawn(async move {
        let _data_dir = data_dir; // deleted once the server stops
        let stopped = async {
            let _ = stopped.await;
        };
        server.run(stopped).await;
    });
    (addr, stop)
}

async fn join(addr: &ServerAddr, nickname: &str) -> (Client, Events) {
    let joined = yodel_client::connect(addr, nickname.into()).await.unwrap();
    assert_eq!(joined.roster.me().nickname, nickname);
    (joined.client, joined.events)
}

async fn next(events: &mut Events) -> Event {
    let event = timeout(PROMPT, events.next()).await;
    event.expect("no event in time").expect("no more events")
}

/// Checks that the next event is the last one. Returns its reason.
async fn disconnected(events: &mut Events) -> Option<String> {
    let Event::Disconnected { reason } = next(events).await else {
        panic!("expected to be disconnected");
    };
    assert_eq!(events.next().await, None);
    reason
}

/// Checks that the next event is this chat.
async fn expect_chat(events: &mut Events, channel_id: u64, author: &str, text: &str) {
    let Event::Chat { message } = next(events).await else {
        panic!("expected chat");
    };
    assert_eq!(
        (message.channel_id, &*message.author, &*message.text),
        (channel_id, author, text)
    );
}

async fn create_chess(client: &Client, events: &mut Events) -> u64 {
    client.create_channel("Chess").await.unwrap();
    let Event::ChannelCreated { channel } = next(events).await else {
        panic!("expected a channel");
    };
    assert_eq!(channel.name, "chess");
    channel.id
}

#[tokio::test]
async fn events_follow_someone_from_arrival_to_departure() {
    let (addr, _stop) = start_server();
    let (tim, mut events) = join(&addr, "tim").await;
    let chess = create_chess(&tim, &mut events).await;

    let (nova, _nova_events) = join(&addr, "nova").await;
    nova.join(chess).await.unwrap();
    nova.send_chat(chess, "hi".into()).await.unwrap();
    nova.finish().await;

    let in_channel = |channel_id| User {
        channel_id,
        ..nova.roster().me().clone()
    };
    let user = in_channel(LOBBY_ID);
    assert_eq!(next(&mut events).await, Event::UserJoined { user });
    let user = in_channel(chess);
    assert_eq!(
        next(&mut events).await,
        Event::UserMoved { user: user.clone() }
    );
    // We hear about chat in channels we aren't in.
    expect_chat(&mut events, chess, "nova", "hi").await;
    assert_eq!(next(&mut events).await, Event::UserLeft { user });
    assert_eq!(tim.roster().users().count(), 1);
}

#[tokio::test]
async fn our_own_moves_count_at_once_and_are_reported_once() {
    let (addr, _stop) = start_server();
    let (tim, mut events) = join(&addr, "tim").await;
    let chess = create_chess(&tim, &mut events).await;

    for channel_id in [chess, LOBBY_ID, chess] {
        assert!(!tim.join(channel_id).await.unwrap(), "the mic was off");
        assert_eq!(tim.roster().channel_id(), channel_id);
    }
    // Already there.
    tim.join(chess).await.unwrap();
    tim.send_chat(chess, "hi".into()).await.unwrap();

    for channel_id in [chess, LOBBY_ID, chess] {
        let Event::UserMoved { user } = next(&mut events).await else {
            panic!("expected a move");
        };
        assert_eq!(user.channel_id, channel_id);
    }
    // The server has confirmed every move by now.
    expect_chat(&mut events, chess, "tim", "hi").await;
    assert_eq!(tim.roster().channel_id(), chess);
}

#[tokio::test]
async fn history_is_answered_in_order() {
    let (addr, _stop) = start_server();
    let (tim, mut events) = join(&addr, "tim").await;
    for text in ["a", "b", "c"] {
        tim.send_chat(LOBBY_ID, text.into()).await.unwrap();
        expect_chat(&mut events, LOBBY_ID, "tim", text).await;
    }

    tim.get_history(LOBBY_ID, None, 2).await.unwrap();
    tim.get_history(LOBBY_ID, Some(2), 2).await.unwrap();
    for (expected, expected_more) in [(vec!["b", "c"], true), (vec!["a"], false)] {
        let Event::History { messages, more, .. } = next(&mut events).await else {
            panic!("expected history");
        };
        let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!((texts, more), (expected, expected_more));
    }
}

#[tokio::test]
async fn mistakes_do_not_end_the_connection() {
    let (addr, _stop) = start_server();
    let (tim, mut events) = join(&addr, "tim").await;

    // The server would hang up on any of these.
    assert!(tim.join(99).await.is_err());
    assert!(tim.send_chat(99, "hi".into()).await.is_err());
    assert!(tim.get_history(99, None, 20).await.is_err());
    let long = "x".repeat(yodel_proto::MAX_CHAT_BYTES + 1);
    assert!(tim.send_chat(LOBBY_ID, long).await.is_err());

    assert!(tim.create_channel("two words").await.is_err());
    tim.create_channel("lobby").await.unwrap();
    assert!(matches!(next(&mut events).await, Event::Error { .. }));

    tim.send_chat(LOBBY_ID, "still here".into()).await.unwrap();
    expect_chat(&mut events, LOBBY_ID, "tim", "still here").await;
}

#[tokio::test]
async fn the_mic_needs_voice() {
    let (addr, _stop) = start_server();
    let (tim, _events) = join(&addr, "tim").await;
    assert_eq!(tim.set_mic(true), MicState::Unavailable);
    assert_eq!(tim.mic(), MicState::Unavailable);
    tim.set_deafened(true);
    assert!(!tim.is_deafened());
    assert!(tim.voice_stats().is_empty());
}

#[tokio::test]
async fn a_refusal_says_why() {
    let (addr, _stop) = start_server();
    let refused = yodel_client::connect(&addr, " ".into()).await;
    let error = refused.err().expect("connected").to_string();
    assert!(error.starts_with("server refused: "), "{error}");
}

#[tokio::test]
async fn leaving_is_an_ordinary_goodbye() {
    let (addr, _stop) = start_server();
    let (_tim, mut events) = join(&addr, "tim").await;

    let (finished, mut finished_events) = join(&addr, "finished").await;
    finished.finish().await;
    assert_eq!(disconnected(&mut finished_events).await, None);
    assert!(finished.join(LOBBY_ID).await.is_err());
    assert!(finished.send_chat(LOBBY_ID, "hi".into()).await.is_err());

    let (closed, mut closed_events) = join(&addr, "closed").await;
    closed.close().await;
    assert_eq!(disconnected(&mut closed_events).await, None);

    let (dropped, mut dropped_events) = join(&addr, "dropped").await;
    drop(dropped);
    assert_eq!(disconnected(&mut dropped_events).await, None);

    // Others see each of them leave, without waiting for the idle timeout.
    for name in ["finished", "closed", "dropped"] {
        assert!(matches!(
            next(&mut events).await,
            Event::UserJoined { user } if user.nickname == name
        ));
        assert!(matches!(
            next(&mut events).await,
            Event::UserLeft { user } if user.nickname == name
        ));
    }
}

#[tokio::test]
async fn a_server_shutdown_gives_its_reason() {
    let (addr, stop) = start_server();
    let (_tim, mut events) = join(&addr, "tim").await;
    stop.send(()).unwrap();
    let reason = disconnected(&mut events).await;
    assert_eq!(reason.as_deref(), Some("server is shutting down"));
}

/// Takes as long as the server's idle timeout (15s), or 5s more if a keep-alive
/// is sent after the server's last packet, since that restarts the timeout.
#[test]
fn a_server_that_vanishes_is_noticed() {
    let server_runtime = tokio::runtime::Runtime::new().unwrap();
    let (addr, _stop) = server_runtime.block_on(async { start_server() });
    let client_runtime = tokio::runtime::Runtime::new().unwrap();
    client_runtime.block_on(async {
        let (_tim, mut events) = join(&addr, "tim").await;
        server_runtime.shutdown_background();
        let last = timeout(Duration::from_secs(30), events.next()).await;
        let reason = Some("lost contact with the server".into());
        assert_eq!(last.unwrap(), Some(Event::Disconnected { reason }));
    });
}

/// Welcomes one client, and then sends it garbage.
#[tokio::test]
async fn an_unreadable_server_is_left() {
    let key = rcgen::generate_simple_self_signed(["yodel".to_string()]).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut crypto = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![key.cert.der().clone()],
            key.signing_key.serialize_der().try_into().unwrap(),
        )
        .unwrap();
    crypto.alpn_protocols = vec![yodel_proto::ALPN.to_vec()];
    let crypto = QuicServerConfig::try_from(crypto).unwrap();
    let config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    let endpoint = Endpoint::server(config, (Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let addr = endpoint.local_addr().unwrap().to_string().parse().unwrap();
    let server = tokio::spawn(async move {
        let connection = endpoint.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = connection.accept_bi().await.unwrap();
        let _: Option<ClientMsg> = read_msg(&mut recv).await.unwrap();
        let welcome = ServerMsg::Welcome {
            user_id: 1,
            users: vec![User {
                id: 1,
                nickname: "tim".into(),
                channel_id: LOBBY_ID,
            }],
            channels: vec![Channel {
                id: LOBBY_ID,
                name: "lobby".into(),
            }],
        };
        write_msg(&mut send, &welcome).await.unwrap();
        send.write_all(&[0xff; 64]).await.unwrap();
        connection.closed().await;
    });

    let Connected {
        client: _client,
        mut events,
        ..
    } = yodel_client::connect(&addr, "tim".into()).await.unwrap();
    assert!(disconnected(&mut events).await.is_some());
    // We hung up, and didn't leave the server waiting.
    timeout(PROMPT, server).await.unwrap().unwrap();
}
