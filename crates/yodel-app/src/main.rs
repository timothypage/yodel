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

fn main() {
    tauri::Builder::default()
        .manage(Current::default())
        .invoke_handler(tauri::generate_handler![connect, disconnect, subscribe])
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
