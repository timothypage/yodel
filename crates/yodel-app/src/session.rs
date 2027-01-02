//! One connection to a server, and who is told about it. Knows nothing of Tauri,
//! so that it can be tested without a window.

use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::{
    sync::Mutex,
    task::{JoinHandle, spawn_blocking},
};
use yodel_client::{Client, Connected, Events, MicState, ServerAddr};

use crate::update::{Snapshot, Update};

pub struct Session {
    client: Arc<Client>,
    /// Locked by `forwarding` for as long as it runs.
    events: Arc<Mutex<Events>>,
    /// Passes events on to the latest subscriber. Ends by itself only after the
    /// last event.
    forwarding: Option<JoinHandle<()>>,
    /// Why voice couldn't be started.
    voice_problem: Option<String>,
}

impl Session {
    /// Joins a server, without voice.
    pub async fn connect(server: &str, nickname: String) -> Result<Self> {
        let server: ServerAddr = server
            .parse()
            .with_context(|| format!("\"{server}\" is not a server address"))?;
        let Connected { client, events, .. } = yodel_client::connect(&server, nickname).await?;
        Ok(Self {
            client: Arc::new(client),
            events: Arc::new(Mutex::new(events)),
            forwarding: None,
            voice_problem: None,
        })
    }

    /// Opens the microphone and speakers. If that fails we stay connected, and
    /// the next snapshot says why.
    pub async fn start_voice(&mut self) {
        let client = self.client.clone();
        let started = spawn_blocking(move || client.start_voice()).await;
        self.voice_problem = match started {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(format!("{e:#}")),
            Err(e) => Some(e.to_string()),
        };
    }

    /// Sends a snapshot and then every event, in place of any earlier subscriber.
    /// Returns `false`, and sends nothing, if that one was already told that the
    /// connection ended.
    ///
    /// Events wait for the first subscriber. Some may already be in the snapshot,
    /// so whoever takes them in must not mind seeing them twice.
    pub async fn subscribe(&mut self, send: impl Fn(Update) + Send + 'static) -> bool {
        if let Some(forwarding) = self.forwarding.take() {
            // Only ever stops between two events, so none is lost.
            forwarding.abort();
            if forwarding.await.is_ok() {
                return false;
            }
        }
        send(Update::Snapshot(self.snapshot()));
        let events = self.events.clone();
        self.forwarding = Some(tokio::spawn(async move {
            let mut events = events.lock().await;
            while let Some(event) = events.next().await {
                send(event.into());
            }
        }));
        true
    }

    /// Says goodbye to the server. The subscriber still gets the last events.
    pub async fn close(self) {
        self.client.close().await;
    }

    fn snapshot(&self) -> Snapshot {
        let roster = self.client.roster();
        let mic = self.client.mic();
        let voice_problem = match mic {
            // The event with the reason may have gone to an earlier subscriber.
            MicState::Failed => Some("a sound device failed".into()),
            _ => self.voice_problem.clone(),
        };
        Snapshot {
            user_id: roster.user_id(),
            users: roster.users().cloned().map(Into::into).collect(),
            channels: roster.channels().cloned().map(Into::into).collect(),
            mic: mic.into(),
            deafened: self.client.is_deafened(),
            voice_problem,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Duration};

    use tempfile::TempDir;
    use tokio::{
        sync::{mpsc, oneshot},
        time::timeout,
    };
    use yodel_server::Server;

    use super::*;

    /// Comfortably below the 15s idle timeout, so passing means a real goodbye.
    const PROMPT: Duration = Duration::from_secs(4);

    /// Runs until the sender is used or dropped.
    fn start_server() -> (String, oneshot::Sender<()>) {
        let data_dir = TempDir::new().unwrap();
        let server = Server::bind((Ipv4Addr::LOCALHOST, 0).into(), data_dir.path()).unwrap();
        let addr = server.local_addr().unwrap().to_string();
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

    async fn join(addr: &str, nickname: &str) -> Session {
        Session::connect(addr, nickname.into()).await.unwrap()
    }

    async fn subscribe(session: &mut Session) -> mpsc::UnboundedReceiver<Update> {
        let (tx, rx) = mpsc::unbounded_channel();
        let subscribed = session.subscribe(move |update| {
            let _ = tx.send(update);
        });
        assert!(subscribed.await);
        rx
    }

    async fn next(updates: &mut mpsc::UnboundedReceiver<Update>) -> Update {
        let update = timeout(PROMPT, updates.recv()).await;
        update.expect("no update in time").expect("no more updates")
    }

    async fn expect_snapshot(
        updates: &mut mpsc::UnboundedReceiver<Update>,
        nicknames: &[&str],
    ) -> Snapshot {
        let Update::Snapshot(snapshot) = next(updates).await else {
            panic!("expected a snapshot");
        };
        let present: Vec<_> = snapshot.users.iter().map(|u| &*u.nickname).collect();
        assert_eq!(present, nicknames);
        snapshot
    }

    #[tokio::test]
    async fn a_snapshot_comes_before_the_events() {
        let (addr, _stop) = start_server();
        let mut tim = join(&addr, "tim").await;
        let mut updates = subscribe(&mut tim).await;
        let snapshot = expect_snapshot(&mut updates, &["tim"]).await;
        assert_eq!(snapshot.user_id, snapshot.users[0].id);
        assert_eq!(snapshot.channels[0].name, "lobby");

        let nova = join(&addr, "nova").await;
        nova.close().await;
        assert!(matches!(
            next(&mut updates).await,
            Update::UserJoined { user } if user.nickname == "nova"
        ));
        assert!(matches!(
            next(&mut updates).await,
            Update::UserLeft { user } if user.nickname == "nova"
        ));
    }

    /// As when the webview reloads.
    #[tokio::test]
    async fn a_new_subscriber_replaces_the_old_one() {
        let (addr, _stop) = start_server();
        let mut tim = join(&addr, "tim").await;
        let mut before = subscribe(&mut tim).await;
        expect_snapshot(&mut before, &["tim"]).await;
        let _nova = join(&addr, "nova").await;
        next(&mut before).await;

        let mut after = subscribe(&mut tim).await;
        expect_snapshot(&mut after, &["tim", "nova"]).await;
        let _max = join(&addr, "max").await;
        assert!(matches!(next(&mut after).await, Update::UserJoined { .. }));
        assert!(before.recv().await.is_none());
    }

    #[tokio::test]
    async fn the_end_is_told_once_even_to_a_late_subscriber() {
        let (addr, stop) = start_server();
        let mut tim = join(&addr, "tim").await;
        stop.send(()).unwrap();
        // Long enough for the news to arrive before anyone listens.
        tokio::time::sleep(Duration::from_millis(200)).await;

        let mut updates = subscribe(&mut tim).await;
        expect_snapshot(&mut updates, &["tim"]).await;
        assert!(matches!(
            next(&mut updates).await,
            Update::Disconnected { reason: Some(reason) } if reason == "server is shutting down"
        ));
        assert!(updates.recv().await.is_none());
        assert!(!tim.subscribe(|_| panic!("nothing is left to say")).await);
    }

    #[tokio::test]
    async fn closing_still_tells_the_subscriber() {
        let (addr, _stop) = start_server();
        let mut tim = join(&addr, "tim").await;
        let mut updates = subscribe(&mut tim).await;
        expect_snapshot(&mut updates, &["tim"]).await;
        tim.close().await;
        assert!(matches!(
            next(&mut updates).await,
            Update::Disconnected { reason: None }
        ));
    }

    #[tokio::test]
    async fn a_bad_address_is_explained() {
        let error = Session::connect("example.com:x", "tim".into()).await;
        let error = format!("{:#}", error.err().expect("connected"));
        assert!(
            error.starts_with("\"example.com:x\" is not a server address: invalid port"),
            "{error}"
        );
    }
}
