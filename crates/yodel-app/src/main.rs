//! The desktop app: connects `yodel-client` to the UI in `ui/`. Commands come in
//! from the webview, and everything else goes back as one stream of [`Update`]s.

mod session;
mod update;

use tauri::{Manager, State, WindowEvent, async_runtime, ipc::Channel};
use tokio::sync::Mutex;

use session::Session;
use update::Update;

/// The connection, if there is one. It stays locked while connecting, so that
/// whatever comes next, such as closing the window, finds the result.
#[derive(Default)]
struct Current(Mutex<Option<Session>>);

impl Current {
    /// Only for what is quick. Waiting for the network with this locked would
    /// keep the window from closing.
    async fn with<T>(&self, f: impl FnOnce(&Session) -> T) -> Result<T, String> {
        let session = self.0.lock().await;
        session.as_ref().map(f).ok_or("not connected".into())
    }
}

/// Joins a server, leaving the one we were on.
#[tauri::command]
async fn connect(
    current: State<'_, Current>,
    server: String,
    nickname: String,
) -> Result<(), String> {
    let mut current = current.0.lock().await;
    if let Some(old) = current.take() {
        old.close().await;
    }
    let mut session = Session::connect(&server, nickname)
        .await
        .map_err(|e| format!("{e:#}"))?;
    session.start_voice().await;
    *current = Some(session);
    Ok(())
}

#[tauri::command]
async fn disconnect(current: State<'_, Current>) -> Result<(), String> {
    if let Some(session) = current.0.lock().await.take() {
        session.close().await;
    }
    Ok(())
}

/// Sends a snapshot and then everything that happens, until this is called again.
/// Returns `false`, and sends nothing, if we aren't connected.
#[tauri::command]
async fn subscribe(
    current: State<'_, Current>,
    on_update: Channel<Update>,
) -> Result<bool, String> {
    let mut current = current.0.lock().await;
    let Some(session) = &mut *current else {
        return Ok(false);
    };
    let subscribed = session
        .subscribe(move |update| {
            // Fails only if the window is gone.
            let _ = on_update.send(update);
        })
        .await;
    if !subscribed {
        *current = None;
    }
    Ok(subscribed)
}

/// Sends chat to any channel, whether or not we are in it.
#[tauri::command]
async fn send_chat(
    current: State<'_, Current>,
    channel_id: u64,
    text: String,
) -> Result<(), String> {
    let client = current.with(Session::client).await?;
    let sent = client.send_chat(channel_id, text).await;
    sent.map_err(|e| format!("{e:#}"))
}

/// Asks for the newest messages older than `before`, or the newest of all. The
/// subscriber gets the answer.
#[tauri::command]
async fn get_history(
    current: State<'_, Current>,
    channel_id: u64,
    before: Option<u64>,
) -> Result<(), String> {
    let asked = current
        .with(|session| session.get_history(channel_id, before))
        .await?;
    asked.await.map_err(|e| format!("{e:#}"))
}

/// Moves us to a channel, which turns the mic off.
#[tauri::command]
async fn join(current: State<'_, Current>, channel_id: u64) -> Result<(), String> {
    let client = current.with(Session::client).await?;
    let joined = client.join(channel_id).await;
    joined.map(drop).map_err(|e| format!("{e:#}"))
}

/// Fails only if the name can't be right. The subscriber hears whether the server
/// created the channel.
#[tauri::command]
async fn create_channel(current: State<'_, Current>, name: String) -> Result<(), String> {
    let client = current.with(Session::client).await?;
    let asked = client.create_channel(&name).await;
    asked.map_err(|e| format!("{e:#}"))
}

fn main() {
    tauri::Builder::default()
        .manage(Current::default())
        .invoke_handler(tauri::generate_handler![
            connect,
            disconnect,
            subscribe,
            send_chat,
            get_history,
            join,
            create_channel,
        ])
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            // Say goodbye first, or others would see us linger. That can take a
            // moment, so don't make anyone watch.
            api.prevent_close();
            let _ = window.hide();
            let window = window.clone();
            async_runtime::spawn(async move {
                let session = window.state::<Current>().0.lock().await.take();
                if let Some(session) = session {
                    session.close().await;
                }
                let _ = window.destroy();
            });
        })
        .run(tauri::generate_context!())
        .expect("failed to start the app");
}
