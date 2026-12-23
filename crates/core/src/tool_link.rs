//! How Soar tools on one computer find and ask things of each other. (Visual
//! Soar has the same code in Java, in its `link` package.)
//!
//! Each running tool listens on a port of the loopback interface, and says
//! which in `~/.soar-link/<app>-<pid>.json`: `{app, pid, port, token}`. A
//! request is one connection: one line of JSON with the file's token, a
//! `command` and its arguments, answered by one line of JSON, `{ok: true,
//! ...}` or `{ok: false, error}`. The token keeps out programs that cannot
//! read the user's files, such as web pages.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The debugger's name in the link folder.
pub const DEBUGGER: &str = "soar-debugger";
/// Visual Soar's name in the link folder.
pub const VISUAL_SOAR: &str = "visual-soar";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_LINE: u64 = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Entry {
    app: String,
    pid: u32,
    port: u16,
    token: String,
}

/// Another tool that is, or was, running.
pub struct Peer {
    file: PathBuf,
    entry: Entry,
}

impl Peer {
    /// The tool's process.
    pub fn pid(&self) -> u32 {
        self.entry.pid
    }

    /// Sends a request; an `ok: false` reply is an `Err` with its message.
    pub fn request(&self, command: &str, mut args: Value) -> Result<Value, String> {
        args["command"] = json!(command);
        args["token"] = json!(self.entry.token);
        let reply = self.exchange(&args).map_err(|e| e.to_string())?;
        if reply["ok"] == true {
            Ok(reply)
        } else {
            Err(reply["error"]
                .as_str()
                .unwrap_or("it gave no reason")
                .to_owned())
        }
    }

    fn exchange(&self, request: &Value) -> io::Result<Value> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.entry.port));
        let mut stream =
            TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).inspect_err(|e| {
                if e.kind() == io::ErrorKind::ConnectionRefused {
                    // The tool ended without removing its file.
                    let _ = std::fs::remove_file(&self.file);
                }
            })?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        write_line(&mut stream, request)?;
        read_line(&stream)
    }
}

/// The folder where running tools say how to reach them. `user.home`, which
/// Visual Soar uses, is `USERPROFILE` on Windows whatever `HOME` says.
pub fn default_dir() -> Option<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    Some(PathBuf::from(std::env::var_os(home)?).join(".soar-link"))
}

/// The running tools of a kind, the latest started first. Some may have
/// ended.
pub fn peers(dir: &Path, app: &str) -> Vec<Peer> {
    let mut found: Vec<(SystemTime, Peer)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let file = e.path();
            let entry: Entry = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
            let modified = e.metadata().ok()?.modified().ok()?;
            (entry.app == app).then_some((modified, Peer { file, entry }))
        })
        .collect();
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    found.into_iter().map(|(_, peer)| peer).collect()
}

/// A tool's own listener. Dropping it removes its file.
pub struct Listener {
    file: PathBuf,
    port: u16,
    closed: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        self.closed.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for a connection.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

/// Answers requests on a thread of its own. `handler` gets each request with
/// the right token; the object it returns is sent with `ok: true`.
pub fn listen(
    dir: &Path,
    app: &str,
    handler: impl Fn(&Value) -> Result<Value, String> + Send + 'static,
) -> io::Result<Listener> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = socket.local_addr()?.port();
    let file = write_file(
        dir,
        &Entry {
            app: app.to_owned(),
            pid: std::process::id(),
            port,
            token: token.clone(),
        },
    )?;
    let closed = Arc::new(AtomicBool::new(false));
    let listener = Listener {
        file,
        port,
        closed: closed.clone(),
    };
    std::thread::Builder::new()
        .name("tool-link".into())
        .spawn(move || {
            for stream in socket.incoming() {
                if closed.load(Ordering::SeqCst) {
                    break;
                }
                // A caller that goes away needs no answer.
                let _ = stream.and_then(|s| answer(s, &token, &handler));
            }
        })?;
    Ok(listener)
}

fn write_file(dir: &Path, entry: &Entry) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = format!("{}-{}", entry.app, entry.pid);
    let partial = dir.join(format!("{name}.tmp"));
    let _ = std::fs::remove_file(&partial);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&partial)?
        .write_all(&serde_json::to_vec(entry)?)?;
    // Whole or not at all: another tool may be reading the folder.
    let file = dir.join(format!("{name}.json"));
    std::fs::rename(&partial, &file)?;
    Ok(file)
}

fn answer(
    mut stream: TcpStream,
    token: &str,
    handler: &impl Fn(&Value) -> Result<Value, String>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let request = read_line(&stream)?;
    if request["token"] != token {
        return Ok(());
    }
    let reply = match handler(&request) {
        Ok(mut reply) => {
            reply["ok"] = json!(true);
            reply
        }
        Err(error) => json!({ "ok": false, "error": error }),
    };
    write_line(&mut stream, &reply)
}

fn read_line(stream: &TcpStream) -> io::Result<Value> {
    let mut line = String::new();
    BufReader::new(stream.take(MAX_LINE)).read_line(&mut line)?;
    if !line.ends_with('\n') {
        return Err(io::Error::other("it sent no complete message"));
    }
    Ok(serde_json::from_str(&line)?)
}

fn write_line(stream: &mut TcpStream, message: &Value) -> io::Result<()> {
    stream.write_all(format!("{message}\n").as_bytes())
}

/// Whether two paths name one file.
pub fn same_file(a: &Path, b: &Path) -> bool {
    // The names are compared first, so that the disk is asked about few files.
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    name(a) == name(b)
        && match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("soar-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_and_answers() {
        let dir = test_dir("asks");
        let listener = listen(&dir, "a-tool", |r| match r["command"].as_str() {
            Some("echo") => Ok(json!({ "text": r["text"] })),
            _ => Err("unknown".into()),
        })
        .unwrap();
        let found = peers(&dir, "a-tool");
        assert_eq!(found.len(), 1);
        let text = "grüß\n\"dich\"";
        let reply = found[0].request("echo", json!({ "text": text })).unwrap();
        assert_eq!(reply["text"], text);
        assert_eq!(found[0].request("x", json!({})).unwrap_err(), "unknown");
        assert!(peers(&dir, "another-tool").is_empty());

        // Without the token there is no answer.
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, found[0].entry.port)).unwrap();
        write_line(&mut stream, &json!({ "command": "echo", "token": "guess" })).unwrap();
        assert!(read_line(&stream).is_err());

        drop(listener);
        assert!(peers(&dir, "a-tool").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgets_tools_that_ended() {
        let dir = test_dir("ended");
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|s| s.local_addr())
            .unwrap()
            .port();
        write_file(
            &dir,
            &Entry {
                app: "a-tool".into(),
                pid: 1,
                port,
                token: "t".into(),
            },
        )
        .unwrap();
        assert!(peers(&dir, "a-tool")[0].request("x", json!({})).is_err());
        assert!(peers(&dir, "a-tool").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
