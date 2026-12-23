//! The desktop app: hosts the debugger core in-process. The UI sends
//! protocol requests through one Tauri command, `dap`, which returns the
//! response (and any events it caused at once); events the core sends later
//! (trace growth, `stopped`, `terminated`) arrive as `dap-event` window
//! events.

use std::sync::Mutex;

use soar_debugger_core::protocol::Message;
use soar_debugger_core::session::Session;
use soar_debugger_core::startup::StartupOptions;
use soar_debugger_core::tool_link::Listener;
use tauri::{Emitter, Manager};

struct Core(Session);

/// Keeps the debugger reachable from Visual Soar while the window is open.
struct EditorLink(Mutex<Option<Listener>>);

/// Handles one protocol message from the UI and returns the replies.
///
/// Runs on a blocking thread: some requests (a typed `run`, `launch`) wait
/// on the kernel, and other requests (such as `pause`) must still be served
/// meanwhile.
#[tauri::command]
async fn dap(message: Message, core: tauri::State<'_, Core>) -> Result<Vec<Message>, String> {
    let session = core.0.clone();
    tauri::async_runtime::spawn_blocking(move || session.handle(message))
        .await
        .map_err(|e| e.to_string())
}

/// The configuration file: `~/.soar-debugger/settings.json`.
fn settings_path() -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("no home folder")?;
    Ok(std::path::PathBuf::from(home)
        .join(".soar-debugger")
        .join("settings.json"))
}

/// The configuration file's text, if there is one.
#[tauri::command]
fn read_settings() -> Result<Option<String>, String> {
    match std::fs::read_to_string(settings_path()?) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the configuration file and returns its path.
#[tauri::command]
fn write_settings(text: String) -> Result<String, String> {
    let path = settings_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// The command-line options, such as `-remote -port N -agent NAME` from an
/// application's `Agent::SpawnDebugger`.
#[tauri::command]
fn startup_options() -> StartupOptions {
    StartupOptions::parse(std::env::args().skip(1))
}

/// Shows the debugger's window over the program that asked for it.
fn bring_to_front(app: &tauri::AppHandle) {
    for window in app.webview_windows().values() {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let session = Session::new(std::sync::Arc::new(move |event: Message| {
                let shows_rule = matches!(&event, Message::Event(e)
                    if e.event == "soar/ruleFromEditor" && e.body["action"] == "matches");
                let _ = handle.emit("dap-event", event);
                if shows_rule {
                    bring_to_front(&handle);
                }
            }));
            // The debugger works without the link, so a failure is only reported.
            let link = session
                .listen_for_editors()
                .inspect_err(|e| eprintln!("Visual Soar will not find the debugger: {e}"))
                .ok();
            app.manage(EditorLink(Mutex::new(link)));
            app.manage(Core(session));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            dap,
            read_settings,
            write_settings,
            startup_options
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                window.state::<EditorLink>().0.lock().unwrap().take();
                // Detach, and stop a kernel the debugger launched.
                let session = window.state::<Core>().0.clone();
                let _ = session.handle(Message::Request(soar_debugger_core::protocol::Request {
                    seq: 0,
                    command: "disconnect".into(),
                    arguments: serde_json::Value::Null,
                }));
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running the Soar debugger");
}
