//! `soar-debug-server`: the debugger core without a user interface.
//!
//! Speaks the client protocol (DAP framing) over stdin/stdout, or over TCP
//! with `--port N`. Visual Soar and IDEs attach to the core this way; the
//! standalone app links the core directly instead.
//!
//! The client attaches to a kernel with an `attach` request (`{host, port}`
//! of a kernel listening for SML connections, or `{kernel: "fake"}`), or
//! starts one with `launch` (`{soarPath, source}`).
//!
//! Requests are handled in order on a worker thread, except `pause`, which
//! is handled at once so it can stop a run. Runs started with `next`,
//! `continue` and the like answer at once and report `stopped` later.
//! Responses and events share one writer.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use soar_debugger_core::protocol::{Message, read_message, write_message};
use soar_debugger_core::session::Session;

const USAGE: &str = "usage: soar-debug-server [--port N] [--version]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => serve(io::stdin().lock(), io::stdout()),
        [flag] if flag == "--version" => {
            println!("soar-debug-server {}", soar_debugger_core::VERSION);
            Ok(())
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        [flag, port] if flag == "--port" => match port.parse::<u16>() {
            Ok(port) => serve_tcp(port),
            Err(_) => {
                eprintln!("bad port: {port}\n{USAGE}");
                return ExitCode::from(2);
            }
        },
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("soar-debug-server: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Accepts one client at a time on localhost.
fn serve_tcp(port: u16) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("listening on {}", listener.local_addr()?);
    for stream in listener.incoming() {
        let stream = stream?;
        serve(stream.try_clone()?, stream)?;
    }
    Ok(())
}

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(writer: &Writer, message: &Message) {
    let mut w = writer.lock().unwrap();
    // A client that has gone away cannot be told anything.
    let _ = write_message(&mut *w, message);
}

/// Runs one session until the client disconnects or closes the stream.
fn serve(input: impl Read, output: impl Write + Send + 'static) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let writer: Writer = Arc::new(Mutex::new(Box::new(BufWriter::new(output))));
    let events = writer.clone();
    let session = Session::new(Arc::new(move |m| send(&events, &m)));
    // Requests run in order on one worker; `pause` is answered at once so it
    // can stop a run that a typed `run` command is waiting on.
    let busy = Arc::new(AtomicUsize::new(0));
    let (queue, jobs) = mpsc::channel::<Message>();
    {
        let session = session.clone();
        let writer = writer.clone();
        let busy = busy.clone();
        std::thread::spawn(move || {
            for message in jobs {
                for reply in session.handle(message) {
                    send(&writer, &reply);
                }
                busy.fetch_sub(1, Ordering::SeqCst);
            }
        });
    }
    while let Some(message) = read_message(&mut reader)? {
        let command = match &message {
            Message::Request(r) => r.command.clone(),
            _ => continue,
        };
        match command.as_str() {
            "pause" => {
                for reply in session.handle(message) {
                    send(&writer, &reply);
                }
            }
            "disconnect" | "terminate" => {
                // Let queued requests answer first, but do not wait for a
                // run that may never end.
                let deadline = Instant::now() + Duration::from_secs(2);
                while busy.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                for reply in session.handle(message) {
                    send(&writer, &reply);
                }
                break;
            }
            _ => {
                busy.fetch_add(1, Ordering::SeqCst);
                if queue.send(message).is_err() {
                    break;
                }
            }
        }
    }
    // End of input without a disconnect: detach and stop a launched kernel.
    if !session.is_disconnected() {
        let _ = session.handle(Message::Request(soar_debugger_core::protocol::Request {
            seq: 0,
            command: "disconnect".into(),
            arguments: serde_json::Value::Null,
        }));
    }
    Ok(())
}
