//! Runs the server binary over stdio and checks a short DAP exchange.

use std::io::{BufReader, Cursor};
use std::process::{Command, Stdio};

use serde_json::json;
use soar_debugger_core::protocol::{Message, Request, read_message, write_message};

#[test]
fn initialize_evaluate_disconnect() {
    let mut input = Vec::new();
    for (seq, command, arguments) in [
        (1, "initialize", json!({"adapterID": "soar"})),
        (2, "evaluate", json!({"expression": "print s1"})),
        (3, "disconnect", json!({})),
    ] {
        let msg = Message::Request(Request {
            seq,
            command: command.into(),
            arguments,
        });
        write_message(&mut input, &msg).unwrap();
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_soar-debug-server"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("server starts");
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), &input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());

    let mut reader = BufReader::new(Cursor::new(out.stdout));
    let mut replies = Vec::new();
    while let Some(m) = read_message(&mut reader).unwrap() {
        replies.push(m);
    }
    // initialize response, initialized event, evaluate response, disconnect response
    assert_eq!(replies.len(), 4);
    match &replies[2] {
        Message::Response(r) => assert_eq!(r.body["result"], "fake: print s1"),
        other => panic!("expected evaluate response, got {other:?}"),
    }
}
