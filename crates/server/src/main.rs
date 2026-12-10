//! `soar-debug-server`: the debugger core without a user interface.
//!
//! Speaks the client protocol (DAP framing) over stdin/stdout, or over TCP
//! with `--port N`. Visual Soar and IDEs attach to the core this way; the
//! standalone app links the core directly instead.
//!
//! Until the SML adapter lands (stage 1) the server uses the fake kernel.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;

use soar_debugger_core::adapter::FakeKernel;
use soar_debugger_core::protocol::{read_message, write_message};
use soar_debugger_core::session::Session;

const USAGE: &str = "usage: soar-debug-server [--port N] [--version]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => serve(io::stdin().lock(), io::stdout().lock()),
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

/// Runs one session until the client disconnects or closes the stream.
fn serve(input: impl Read, output: impl Write) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let mut writer = BufWriter::new(output);
    let mut session = Session::new(Box::new(FakeKernel::new()));
    while let Some(message) = read_message(&mut reader)? {
        for reply in session.handle(message) {
            write_message(&mut writer, &reply)?;
        }
        if session.is_disconnected() {
            break;
        }
    }
    Ok(())
}
