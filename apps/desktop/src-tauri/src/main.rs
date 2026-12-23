// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(unix)]
mod bridge;

#[cfg(unix)]
fn main() {
    use tauri::Manager;

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("NORN_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(bridge::Bridge::default())
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(bridge::supervise(handle));
            // Bring the window forward on start (some Linux WMs open it behind).
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_focus();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bridge::connection_state,
            bridge::rpc,
            bridge::terminal_attach,
            bridge::terminal_detach,
            bridge::terminal_write,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Norn");
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Norn currently supports Linux and macOS only");
}
