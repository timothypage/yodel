//! Runs a real server on loopback and talks to it over QUIC.

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use quinn::crypto::rustls::QuicClientConfig;
use quinn::{Connection, ConnectionError, Endpoint, RecvStream, SendStream};
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle};
use yodel_proto::{
    ALPN, Channel, ClientMsg, LOBBY_ID, MAX_CHAT_BYTES, MAX_OPUS_BYTES, Message, PROTO_VERSION,
    RelayedVoice, ServerMsg, User, VoiceFrame, read_msg, write_msg,
};
use yodel_server::Server;

/// A running server plus a client endpoint that trusts it.
struct TestServer {
    addr: std::net::SocketAddr,
    client_endpoint: Endpoint,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
    data_dir: TempDir,
}

impl TestServer {
    fn start() -> Self {
        Self::start_in(TempDir::new().unwrap())
    }

    /// Stops the server, and starts another with the same data.
    async fn restart(self) -> Self {
        self.stop.send(()).unwrap();
        self.task.await.unwrap();
        Self::start_in(self.data_dir)
    }

    fn start_in(data_dir: TempDir) -> Self {
        let server = Server::bind((Ipv4Addr::LOCALHOST, 0).into(), data_dir.path()).unwrap();
        let addr = server.local_addr().unwrap();

        // Trust exactly this server's certificate, so TLS is really verified.
        let mut roots = rustls::RootCertStore::empty();
        roots.add(server.certificate().clone()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut crypto = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        crypto.alpn_protocols = vec![ALPN.to_vec()];
        let config =
            quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(crypto).unwrap()));

        let mut client_endpoint = Endpoint::client((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
        client_endpoint.set_default_client_config(config);

        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(server.run(async {
            let _ = stopped.await;
        }));
        Self {
            addr,
            client_endpoint,
            stop,
            task,
            data_dir,
        }
    }

    async fn connect(&self) -> Connection {
        self.client_endpoint
            .connect(self.addr, "yodel")
            .unwrap()
            .await
            .unwrap()
    }

    /// Connects, sends `first`, and returns the server's reply.
    async fn greet(&self, first: ClientMsg) -> (Client, Option<ServerMsg>) {
        let connection = self.connect().await;
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        write_msg(&mut send, &first).await.unwrap();
        let reply = read_msg(&mut recv).await.unwrap();
        let client = Client {
            connection,
            send,
            recv,
        };
        (client, reply)
    }
}

struct Client {
    connection: Connection,
    send: SendStream,
    recv: RecvStream,
}

impl Client {
    async fn say(&mut self, text: &str) {
        write_msg(&mut self.send, &chat(text)).await.unwrap();
    }

    async fn create(&mut self, name: &str) {
        let msg = ClientMsg::CreateChannel { name: name.into() };
        write_msg(&mut self.send, &msg).await.unwrap();
    }

    async fn join(&mut self, channel_id: u64) {
        let msg = ClientMsg::Join { channel_id };
        write_msg(&mut self.send, &msg).await.unwrap();
    }

    /// Reads the next message, which must be an error. Returns the reason.
    async fn next_error(&mut self) -> String {
        match self.next().await {
            ServerMsg::Error { reason } => reason,
            other => panic!("expected Error, got {other:?}"),
        }
    }

    /// Reads the next message, which must be chat. Returns the author and text.
    async fn next_chat(&mut self) -> (String, String) {
        match self.next().await {
            ServerMsg::Chat { message } => (message.author, message.text),
            other => panic!("expected Chat, got {other:?}"),
        }
    }

    /// Asks for lobby history. Returns the messages, and whether there are more.
    async fn history(&mut self, before: Option<u64>, limit: u16) -> (Vec<Message>, bool) {
        let msg = ClientMsg::GetHistory {
            channel_id: LOBBY_ID,
            before,
            limit,
        };
        write_msg(&mut self.send, &msg).await.unwrap();
        loop {
            match self.next().await {
                ServerMsg::History {
                    channel_id,
                    messages,
                    more,
                } => {
                    assert_eq!(channel_id, LOBBY_ID);
                    return (messages, more);
                }
                ServerMsg::Chat { .. } => {} // sent before we asked
                other => panic!("expected History, got {other:?}"),
            }
        }
    }

    fn speak(&self, seq: u32, opus: &[u8]) {
        let end = false;
        let datagram = VoiceFrame { seq, end, opus }.encode().unwrap();
        self.connection.send_datagram(datagram.into()).unwrap();
    }

    /// Waits for a voice datagram. Returns the speaker, `seq`, and audio.
    async fn hear(&self) -> (u64, u32, Vec<u8>) {
        let datagram = self.connection.read_datagram().await.unwrap();
        let RelayedVoice { from, frame } = RelayedVoice::decode(&datagram).unwrap();
        (from, frame.seq, frame.opus.to_vec())
    }

    async fn next(&mut self) -> ServerMsg {
        read_msg(&mut self.recv).await.unwrap().unwrap()
    }
}

fn hello(nickname: &str) -> ClientMsg {
    ClientMsg::Hello {
        proto_version: PROTO_VERSION,
        nickname: nickname.into(),
    }
}

fn chat(text: &str) -> ClientMsg {
    ClientMsg::Chat {
        channel_id: LOBBY_ID,
        text: text.into(),
    }
}

fn user(id: u64, nickname: &str) -> User {
    User {
        id,
        nickname: nickname.into(),
        channel_id: LOBBY_ID,
    }
}

fn channel(id: u64, name: &str) -> Channel {
    Channel {
        id,
        name: name.into(),
    }
}

fn lobby() -> Channel {
    channel(LOBBY_ID, "lobby")
}

/// What `next_chat` returns.
fn said(author: &str, text: &str) -> (String, String) {
    (author.into(), text.into())
}

fn assert_closed_by_server(reason: ConnectionError) {
    assert!(
        matches!(reason, ConnectionError::ApplicationClosed(_)),
        "{reason:?}"
    );
}

#[tokio::test]
async fn welcome_lists_everyone_including_the_new_user() {
    let server = TestServer::start();

    let (_tim, reply) = server.greet(hello("  tim ")).await;
    let expected = ServerMsg::Welcome {
        user_id: 0,
        users: vec![user(0, "tim")],
        channels: vec![lobby()],
    };
    assert_eq!(reply, Some(expected));

    let (_nova, reply) = server.greet(hello("nova")).await;
    let expected = ServerMsg::Welcome {
        user_id: 1,
        users: vec![user(0, "tim"), user(1, "nova")],
        channels: vec![lobby()],
    };
    assert_eq!(reply, Some(expected));
}

#[tokio::test]
async fn others_are_told_about_a_join() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    let (_nova, _) = server.greet(hello("nova")).await;

    // Tim's first message after Welcome is Nova's join, not his own.
    let expected = ServerMsg::UserJoined {
        user: user(1, "nova"),
    };
    assert_eq!(tim.next().await, expected);
}

#[tokio::test]
async fn simultaneous_joiners_each_see_everyone_once() {
    const CLIENTS: u64 = 20;
    let server = Arc::new(TestServer::start());

    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..CLIENTS {
        let server = server.clone();
        tasks.spawn(async move { server.greet(hello(&format!("user{i}"))).await });
    }

    // Every client stays connected until all of them have been checked.
    let mut clients = tasks.join_all().await;
    for (client, reply) in &mut clients {
        let Some(ServerMsg::Welcome { users, .. }) = reply else {
            panic!("expected Welcome, got {reply:?}");
        };
        let mut seen: Vec<u64> = users.iter().map(|u| u.id).collect();
        while seen.len() < CLIENTS as usize {
            match client.next().await {
                ServerMsg::UserJoined { user } => seen.push(user.id),
                other => panic!("unexpected {other:?}"),
            }
        }
        seen.sort();
        assert_eq!(seen, (0..CLIENTS).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn bad_hellos_get_a_readable_rejection() {
    let server = TestServer::start();
    let version = |proto_version| ClientMsg::Hello {
        proto_version,
        nickname: "tim".into(),
    };

    for (msg, expected) in [
        (version(1), "server uses 2, client uses 1"),
        (version(PROTO_VERSION + 1), "version"),
        (hello("  "), "empty"),
    ] {
        let (mut client, reply) = server.greet(msg).await;
        let Some(ServerMsg::Rejected { reason }) = reply else {
            panic!("expected Rejected, got {reply:?}");
        };
        assert!(reason.contains(expected), "{reason}");

        // The stream ends cleanly, then the server closes the connection.
        let next = read_msg::<_, ServerMsg>(&mut client.recv).await.unwrap();
        assert_eq!(next, None);
        assert_closed_by_server(client.connection.closed().await);
    }
}

#[tokio::test]
async fn protocol_errors_close_only_that_connection() {
    let server = TestServer::start();

    // Chat before Hello.
    let connection = server.connect().await;
    let (mut send, _recv) = connection.open_bi().await.unwrap();
    write_msg(&mut send, &chat("hi")).await.unwrap();
    assert_closed_by_server(connection.closed().await);

    // Garbage instead of a frame.
    let connection = server.connect().await;
    let (mut send, _recv) = connection.open_bi().await.unwrap();
    send.write_all(&[0xff; 64]).await.unwrap();
    assert_closed_by_server(connection.closed().await);

    let (_tim, reply) = server.greet(hello("tim")).await;
    assert!(matches!(reply, Some(ServerMsg::Welcome { .. })));
}

/// Takes as long as the server's Hello timeout (5s).
#[tokio::test]
async fn silent_clients_are_dropped() {
    let server = TestServer::start();
    let connection = server.connect().await;
    // The idle timeout would show up as `TimedOut` instead.
    assert_closed_by_server(connection.closed().await);
}

/// Two connected clients, with the join messages already consumed.
async fn tim_and_nova(server: &TestServer) -> (Client, Client) {
    let (mut tim, _) = server.greet(hello("tim")).await;
    let (nova, _) = server.greet(hello("nova")).await;
    assert!(matches!(tim.next().await, ServerMsg::UserJoined { .. }));
    (tim, nova)
}

#[tokio::test]
async fn chat_reaches_everyone_in_the_same_order() {
    const EACH: usize = 50;
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;

    for i in 0..EACH {
        let (from_tim, from_nova) = (format!("t{i}"), format!("n{i}"));
        tokio::join!(tim.say(&from_tim), nova.say(&from_nova));
    }

    let mut tim_saw = Vec::new();
    let mut nova_saw = Vec::new();
    for _ in 0..EACH * 2 {
        tim_saw.push(tim.next_chat().await);
        nova_saw.push(nova.next_chat().await);
    }
    assert_eq!(tim_saw, nova_saw);

    // Each author's messages also arrive in the order they were sent.
    for (author, prefix) in [("tim", "t"), ("nova", "n")] {
        let texts: Vec<_> = tim_saw.iter().filter(|(from, _)| from == author).collect();
        let expected: Vec<_> = (0..EACH)
            .map(|i| said(author, &format!("{prefix}{i}")))
            .collect();
        assert_eq!(texts, expected.iter().collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn blank_chat_is_ignored() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    tim.say("").await;
    tim.say("  \t ").await;
    tim.say("hi").await;
    assert_eq!(nova.next_chat().await, said("tim", "hi"));
}

#[tokio::test]
async fn longest_chat_is_delivered_and_longer_drops_only_the_sender() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;

    let longest = "x".repeat(MAX_CHAT_BYTES);
    tim.say(&longest).await;
    assert_eq!(nova.next_chat().await, said("tim", &longest));

    tim.say(&format!("{longest}x")).await;
    assert_closed_by_server(tim.connection.closed().await);

    assert_eq!(nova.next().await, ServerMsg::UserLeft { user_id: 0 });
    nova.say("still here").await;
    assert_eq!(nova.next_chat().await, said("nova", "still here"));
}

#[tokio::test]
async fn chat_has_increasing_ids_and_names_its_channel() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    for id in 1..=3 {
        tim.say("hi").await;
        let ServerMsg::Chat { message } = tim.next().await else {
            panic!("expected Chat");
        };
        assert_eq!((message.id, message.channel_id), (id, LOBBY_ID));
    }
}

#[tokio::test]
async fn an_unknown_channel_drops_only_the_sender() {
    let requests = [
        ClientMsg::Chat {
            channel_id: 99,
            text: "hi".into(),
        },
        ClientMsg::GetHistory {
            channel_id: 99,
            before: None,
            limit: 20,
        },
        ClientMsg::Join { channel_id: 99 },
    ];
    for msg in requests {
        let server = TestServer::start();
        let (mut tim, mut nova) = tim_and_nova(&server).await;
        write_msg(&mut tim.send, &msg).await.unwrap();
        let closed = tim.connection.closed().await;
        assert!(closed.to_string().contains("unknown channel"), "{closed}");
        assert_eq!(nova.next().await, ServerMsg::UserLeft { user_id: 0 });
    }
}

#[tokio::test]
async fn history_includes_messages_sent_just_before_asking() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    let (messages, more) = tim.history(None, 20).await;
    assert_eq!((messages, more), (vec![], false));

    for i in 1..=30 {
        tim.say(&format!("m{i}")).await;
    }
    let (newest, more) = tim.history(None, 20).await;
    assert!(more);
    let (oldest, more) = tim.history(Some(newest[0].id), 20).await;
    assert!(!more);

    // Together they are exactly what was sent live.
    for expected in oldest.into_iter().chain(newest) {
        let message = expected.clone();
        assert_eq!(nova.next().await, ServerMsg::Chat { message });
        assert_eq!(expected.text, format!("m{}", expected.id));
    }
}

#[tokio::test]
async fn history_survives_a_restart_and_ids_keep_increasing() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    for _ in 0..50 {
        tim.say("before").await;
    }
    // Wait until the server has them all, but not until they are saved.
    for _ in 0..50 {
        tim.next_chat().await;
    }

    let server = server.restart().await;
    let (mut nova, _) = server.greet(hello("nova")).await;
    nova.say("after").await;
    let (messages, more) = nova.history(None, 100).await;
    assert!(!more);
    let ids: Vec<u64> = messages.iter().map(|m| m.id).collect();
    assert_eq!(ids, (1..=51).collect::<Vec<_>>());
    assert!(messages[..50].iter().all(|m| m.author == "tim"));
    assert_eq!(messages[50].author, "nova");
}

#[tokio::test]
async fn bad_channel_names_get_an_error_and_the_session_continues() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    for (name, expected) in [
        ("two words", "spaces"),
        ("", "empty"),
        ("Lobby", "#lobby already exists"),
    ] {
        tim.create(name).await;
        let reason = tim.next_error().await;
        assert!(reason.contains(expected), "{reason}");
    }
    tim.say("still here").await;
    assert_eq!(tim.next_chat().await, said("tim", "still here"));
}

/// Tim and Nova each create a channel at the same moment, and only one of them
/// can succeed. Returns the new channel, and the reason the other one failed.
async fn race_to_create(
    (tim, tims): (&mut Client, &str),
    (nova, novas): (&mut Client, &str),
) -> (Channel, String) {
    tokio::join!(tim.create(tims), nova.create(novas));
    let mut all_created = Vec::new();
    let mut errors = Vec::new();
    for (client, name) in [(tim, "tim"), (nova, "nova")] {
        // Requests are handled in order, so an error comes before this chat. The
        // winner's channel may be announced before or after it.
        client.say("done").await;
        let mut created = Vec::new();
        let mut done = false;
        while !done || created.is_empty() {
            match client.next().await {
                ServerMsg::ChannelCreated { channel } => created.push(channel),
                ServerMsg::Error { reason } => errors.push(reason),
                ServerMsg::Chat { message } => done |= message.author == name,
                other => panic!("unexpected {other:?}"),
            }
        }
        all_created.append(&mut created);
    }
    // Both saw the same single channel.
    assert_eq!(all_created.len(), 2, "{all_created:?}");
    assert_eq!(all_created[0], all_created[1]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    (all_created.remove(0), errors.remove(0))
}

#[tokio::test]
async fn simultaneous_creators_of_one_channel_get_one_channel() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    let (created, error) = race_to_create((&mut tim, "chess"), (&mut nova, "Chess")).await;
    assert_eq!(created, channel(2, "chess"));
    assert!(error.contains("#chess already exists"), "{error}");
}

#[tokio::test]
async fn simultaneous_creators_cannot_pass_the_channel_limit() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    // With the lobby, this leaves room for one more.
    for n in 2..100 {
        let name = format!("c{n}");
        tim.create(&name).await;
        for client in [&mut tim, &mut nova] {
            let channel = channel(n, &name);
            assert_eq!(client.next().await, ServerMsg::ChannelCreated { channel });
        }
    }
    let (_, error) = race_to_create((&mut tim, "tims"), (&mut nova, "novas")).await;
    assert!(error.contains("already 100 channels"), "{error}");
}

#[tokio::test]
async fn moves_are_announced_once_and_shown_to_newcomers() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    tim.create("chess").await;
    for client in [&mut tim, &mut nova] {
        let channel = channel(2, "chess");
        assert_eq!(client.next().await, ServerMsg::ChannelCreated { channel });
    }

    nova.join(2).await;
    nova.join(2).await; // already there, so nothing happens
    nova.join(LOBBY_ID).await;
    nova.join(2).await;
    for client in [&mut tim, &mut nova] {
        for channel_id in [2, LOBBY_ID, 2] {
            let expected = ServerMsg::UserMoved {
                user_id: 1,
                channel_id,
            };
            assert_eq!(client.next().await, expected);
        }
    }

    // Newcomers start in the lobby.
    let (_max, reply) = server.greet(hello("max")).await;
    let mut in_chess = user(1, "nova");
    in_chess.channel_id = 2;
    let expected = ServerMsg::Welcome {
        user_id: 2,
        users: vec![user(0, "tim"), in_chess, user(2, "max")],
        channels: vec![lobby(), channel(2, "chess")],
    };
    assert_eq!(reply, Some(expected));
}

#[tokio::test]
async fn chat_reaches_every_channel_but_history_is_separate() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    nova.create("chess").await;
    assert!(matches!(
        nova.next().await,
        ServerMsg::ChannelCreated { .. }
    ));
    nova.join(2).await;
    assert!(matches!(nova.next().await, ServerMsg::UserMoved { .. }));

    // Tim stays in the lobby, and writes in both.
    tim.say("in lobby").await;
    let in_chess = ClientMsg::Chat {
        channel_id: 2,
        text: "in chess".into(),
    };
    write_msg(&mut tim.send, &in_chess).await.unwrap();
    for (expected_channel, expected_text) in [(LOBBY_ID, "in lobby"), (2, "in chess")] {
        let ServerMsg::Chat { message } = nova.next().await else {
            panic!("expected Chat");
        };
        assert_eq!(message.channel_id, expected_channel);
        assert_eq!(message.text, expected_text);
    }

    let (messages, _) = nova.history(None, 20).await;
    let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["in lobby"]);
}

#[tokio::test]
async fn channels_survive_a_restart_even_if_their_creator_left_at_once() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    nova.create("chess").await;
    nova.send.finish().unwrap();
    let created = ServerMsg::ChannelCreated {
        channel: channel(2, "chess"),
    };
    assert_eq!(tim.next().await, created);

    let server = server.restart().await;
    let (_max, reply) = server.greet(hello("max")).await;
    let expected = ServerMsg::Welcome {
        user_id: 0,
        users: vec![user(0, "max")],
        channels: vec![lobby(), channel(2, "chess")],
    };
    assert_eq!(reply, Some(expected));
}

#[tokio::test]
async fn second_hello_is_a_protocol_error() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    write_msg(&mut tim.send, &hello("tim")).await.unwrap();
    assert_closed_by_server(tim.connection.closed().await);
}

#[tokio::test]
async fn a_client_that_stops_reading_is_dropped() {
    let server = TestServer::start();
    let (mut tim, nova) = tim_and_nova(&server).await;

    // Nova never reads. Her QUIC buffers fill up first, then her queue.
    let text = "x".repeat(MAX_CHAT_BYTES);
    let mut nova_left = false;
    for _ in 0..1000 {
        tim.say(&text).await;
        if let ServerMsg::UserLeft { user_id } = tim.next().await {
            assert_eq!(user_id, 1);
            nova_left = true;
            break;
        }
    }
    assert!(nova_left, "nova should have been dropped");
    assert_closed_by_server(nova.connection.closed().await);

    // `next_chat` would panic on a second UserLeft.
    tim.say("still here").await;
    while tim.next_chat().await.1 != "still here" {}
}

#[tokio::test]
async fn others_are_told_about_a_leave() {
    let server = TestServer::start();

    // Closing the connection.
    let (mut tim, nova) = tim_and_nova(&server).await;
    nova.connection.close(0u8.into(), b"");
    assert_eq!(tim.next().await, ServerMsg::UserLeft { user_id: 1 });

    // Finishing the stream. Everything sent before it still counts.
    let (mut nova, reply) = server.greet(hello("nova")).await;
    let expected = vec![user(0, "tim"), user(2, "nova")];
    assert!(matches!(reply, Some(ServerMsg::Welcome { users, .. }) if users == expected));
    assert!(matches!(tim.next().await, ServerMsg::UserJoined { .. }));
    for _ in 0..50 {
        nova.say("bye").await;
    }
    nova.send.finish().unwrap();
    for _ in 0..50 {
        assert_eq!(tim.next_chat().await, said("nova", "bye"));
    }
    assert_eq!(tim.next().await, ServerMsg::UserLeft { user_id: 2 });
}

#[tokio::test]
async fn shutdown_disconnects_everyone_promptly() {
    let server = TestServer::start();
    let (tim, nova) = tim_and_nova(&server).await;

    server.stop.send(()).unwrap();
    let everything = async {
        assert_closed_by_server(tim.connection.closed().await);
        assert_closed_by_server(nova.connection.closed().await);
        server.task.await.unwrap();
    };
    tokio::time::timeout(Duration::from_secs(4), everything)
        .await
        .expect("shutdown took too long");
}

#[tokio::test]
async fn taken_nicknames_are_numbered_and_reused() {
    async fn join_as_tim(server: &TestServer) -> (Client, String) {
        let (client, reply) = server.greet(hello("tim")).await;
        let Some(ServerMsg::Welcome { user_id, users, .. }) = reply else {
            panic!("expected Welcome, got {reply:?}");
        };
        let me = users.into_iter().find(|u| u.id == user_id).unwrap();
        (client, me.nickname)
    }

    let server = TestServer::start();
    let (mut first, name) = join_as_tim(&server).await;
    assert_eq!(name, "tim");
    let (second, name) = join_as_tim(&server).await;
    assert_eq!(name, "tim-2");
    let (_third, name) = join_as_tim(&server).await;
    assert_eq!(name, "tim-3");

    // Others see the final nickname too.
    let expected = ServerMsg::UserJoined {
        user: user(1, "tim-2"),
    };
    assert_eq!(first.next().await, expected);
    assert!(matches!(first.next().await, ServerMsg::UserJoined { .. }));

    second.connection.close(0u8.into(), b"");
    assert_eq!(first.next().await, ServerMsg::UserLeft { user_id: 1 });
    let (_fourth, name) = join_as_tim(&server).await;
    assert_eq!(name, "tim-2");
}

// Datagrams can be lost even on loopback, so these tests send voice repeatedly
// and never expect an exact count.

const SPEECH_INTERVAL: Duration = Duration::from_millis(5);

/// Speaks until dropped. The audio is the low byte of `seq`, repeated.
async fn keep_speaking(client: &Client) {
    for seq in 0.. {
        client.speak(seq, &[seq as u8; 80]);
        tokio::time::sleep(SPEECH_INTERVAL).await;
    }
}

#[tokio::test]
async fn voice_reaches_everyone_but_the_speaker() {
    let server = TestServer::start();
    let (tim, nova) = tim_and_nova(&server).await;
    let (max, _) = server.greet(hello("max")).await;

    // Nova speaks, so that `from` isn't just the default 0.
    let listen = async {
        for listener in [&tim, &max] {
            for _ in 0..10 {
                let (from, seq, opus) = listener.hear().await;
                assert_eq!(from, 1);
                assert_eq!(opus, [seq as u8; 80]);
            }
        }
    };
    tokio::select! {
        () = listen => {}
        () = keep_speaking(&nova) => {}
        (from, ..) = nova.hear() => panic!("nova heard {from}"),
    }

    // Anything on its way back to Nova would have arrived by now.
    let echo = tokio::time::timeout(Duration::from_millis(200), nova.hear()).await;
    assert!(echo.is_err(), "{echo:?}");
}

/// Checks who hears `speaker`. Nobody else may be speaking.
async fn assert_heard_by(speaker: &Client, listeners: &[&Client], others: &[&Client]) {
    const SILENCE: Duration = Duration::from_millis(200);
    // Skip anything left from before.
    for client in listeners.iter().chain(others) {
        while tokio::time::timeout(SILENCE, client.hear()).await.is_ok() {}
    }
    let listen = async {
        for listener in listeners {
            for _ in 0..10 {
                listener.hear().await;
            }
        }
        // Voice is still flowing, so the others would hear it by now.
        for other in others {
            let heard = tokio::time::timeout(SILENCE, other.hear()).await;
            assert!(heard.is_err(), "{heard:?}");
        }
    };
    tokio::select! {
        () = listen => {}
        () = keep_speaking(speaker) => {}
    }
}

#[tokio::test]
async fn voice_stays_in_the_channel_and_follows_people() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    let (mut max, _) = server.greet(hello("max")).await;
    tim.create("chess").await;
    while !matches!(nova.next().await, ServerMsg::ChannelCreated { .. }) {}
    while !matches!(max.next().await, ServerMsg::ChannelCreated { .. }) {}
    assert_heard_by(&max, &[&tim, &nova], &[]).await;

    nova.join(2).await;
    while !matches!(nova.next().await, ServerMsg::UserMoved { .. }) {}
    assert_heard_by(&max, &[&tim], &[&nova]).await;
    assert_heard_by(&nova, &[], &[&tim, &max]).await;

    max.join(2).await;
    while !matches!(max.next().await, ServerMsg::UserMoved { user_id: 2, .. }) {}
    assert_heard_by(&max, &[&nova], &[&tim]).await;
}

#[tokio::test]
async fn the_largest_voice_frame_is_relayed() {
    let server = TestServer::start();
    let (tim, nova) = tim_and_nova(&server).await;
    let largest = [0xab; MAX_OPUS_BYTES];
    let speak = async {
        loop {
            tim.speak(u32::MAX, &largest);
            tokio::time::sleep(SPEECH_INTERVAL).await;
        }
    };
    tokio::select! {
        heard = nova.hear() => assert_eq!(heard, (0, u32::MAX, largest.to_vec())),
        () = speak => {}
    }
}

#[tokio::test]
async fn a_bad_voice_datagram_drops_only_its_sender() {
    let server = TestServer::start();
    let (mut tim, _) = server.greet(hello("tim")).await;
    let (max, _) = server.greet(hello("max")).await;
    assert!(matches!(tim.next().await, ServerMsg::UserJoined { .. }));

    // `VoiceFrame` refuses to encode this, so build it by hand: seq 0, not the
    // end, and 501 bytes of audio.
    let mut oversized = vec![0, 0, 0xf5, 0x03];
    oversized.extend([0; MAX_OPUS_BYTES + 1]);

    for (bad, reason) in [(vec![0xff; 64], "decode"), (oversized, "too large")] {
        let (nova, reply) = server.greet(hello("nova")).await;
        let Some(ServerMsg::Welcome { user_id, .. }) = reply else {
            panic!("expected Welcome, got {reply:?}");
        };
        assert!(matches!(tim.next().await, ServerMsg::UserJoined { .. }));

        let speak = async {
            // Fails once the server has hung up.
            while nova.connection.send_datagram(bad.clone().into()).is_ok() {
                tokio::time::sleep(SPEECH_INTERVAL).await;
            }
        };
        let (closed, ()) = tokio::join!(nova.connection.closed(), speak);
        assert!(closed.to_string().contains(reason), "{closed}");
        assert_eq!(tim.next().await, ServerMsg::UserLeft { user_id });
    }

    // The others can still talk.
    tokio::select! {
        (from, ..) = tim.hear() => assert_eq!(from, 1),
        () = keep_speaking(&max) => {}
    }
}

#[tokio::test]
async fn chat_works_while_people_are_talking() {
    let server = TestServer::start();
    let (mut tim, mut nova) = tim_and_nova(&server).await;
    // `keep_speaking` borrows the whole client, so a third person talks.
    let (max, _) = server.greet(hello("max")).await;
    assert!(matches!(tim.next().await, ServerMsg::UserJoined { .. }));
    assert!(matches!(nova.next().await, ServerMsg::UserJoined { .. }));

    let chat = async {
        for i in 0..20 {
            assert_eq!(nova.hear().await.0, 2);
            tim.say(&format!("t{i}")).await;
            assert_eq!(nova.next_chat().await, said("tim", &format!("t{i}")));
        }
    };
    tokio::select! {
        () = chat => {}
        () = keep_speaking(&max) => {}
    }
}
