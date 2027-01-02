fn main() {
    // Naming our commands makes each of them need a permission, which
    // `capabilities/main.json` gives to the window.
    let commands = tauri_build::AppManifest::new().commands(&[
        "connect",
        "disconnect",
        "subscribe",
        "send_chat",
        "get_history",
        "join",
        "create_channel",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))
        .expect("failed to prepare the Tauri build");
}
