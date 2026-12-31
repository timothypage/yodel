//! Runs a real server on loopback and talks to it over QUIC.

use std::{net::Ipv4Addr, sync::Arc};

use quinn::crypto::rustls::QuicClientConfig;
use quinn::{Connection, ConnectionError, Endpoint, RecvStream, SendStream};
use yodel_proto::{ALPN, ClientMsg, PROTO_VERSION, ServerMsg, User, read_msg, write_msg};
use yodel_server::Server;

/// A running server plus a client endpoint that trusts it.
struct TestServer {
    addr: std::net::SocketAddr,
    client_endpoint: Endpoint,
}

impl TestServer {
    fn start() -> Self {
        let server = Server::bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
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

        tokio::spawn(server.run());
        Self {
            addr,
            client_endpoint,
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
            _send: send,
            recv,
        };
        (client, reply)
    }
}

struct Client {
    connection: Connection,
    _send: SendStream,
    recv: RecvStream,
}

impl Client {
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

fn user(id: u64, nickname: &str) -> User {
    User {
        id,
        nickname: nickname.into(),
    }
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
    };
    assert_eq!(reply, Some(expected));

    let (_nova, reply) = server.greet(hello("nova")).await;
    let expected = ServerMsg::Welcome {
        user_id: 1,
        users: vec![user(0, "tim"), user(1, "nova")],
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
    let wrong_version = ClientMsg::Hello {
        proto_version: PROTO_VERSION + 1,
        nickname: "tim".into(),
    };

    for (msg, expected) in [(wrong_version, "version"), (hello("  "), "empty")] {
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
    write_msg(&mut send, &ClientMsg::Chat { text: "hi".into() })
        .await
        .unwrap();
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
