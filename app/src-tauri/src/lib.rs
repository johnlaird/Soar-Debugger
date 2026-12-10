//! The desktop app: hosts the debugger core in-process and passes the UI's
//! protocol messages to it through one Tauri command, `dap`.

use std::sync::Mutex;

use soar_debugger_core::adapter::FakeKernel;
use soar_debugger_core::protocol::Message;
use soar_debugger_core::session::Session;

struct Core(Mutex<Session>);

/// Handles one protocol message from the UI and returns the replies.
#[tauri::command]
fn dap(message: Message, core: tauri::State<'_, Core>) -> Result<Vec<Message>, String> {
    let mut session = core.0.lock().map_err(|e| e.to_string())?;
    Ok(session.handle(message))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Stage 1 replaces the fake kernel with the SML adapter.
    let session = Session::new(Box::new(FakeKernel::new()));
    tauri::Builder::default()
        .manage(Core(Mutex::new(session)))
        .invoke_handler(tauri::generate_handler![dap])
        .run(tauri::generate_context!())
        .expect("error while running the Soar debugger");
}
