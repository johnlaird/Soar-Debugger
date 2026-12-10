//! The client protocol.
//!
//! Messages follow the Debug Adapter Protocol base protocol: JSON objects
//! with `seq` and `type` (`request`, `response` or `event`), each sent with a
//! `Content-Length` header. Standard DAP requests (`initialize`, `evaluate`,
//! `continue`, `next`, `pause`, `threads`, ...) keep their DAP meaning; the
//! debugger's own requests (trace, timeline, task panel) are added in later
//! stages under names starting with `soar/`.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One protocol message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Message {
    Request(Request),
    Response(Response),
    Event(Event),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub seq: i64,
    pub command: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub arguments: Value,
}

/// Field names follow DAP exactly, including its snake_case `request_seq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub seq: i64,
    pub request_seq: i64,
    pub success: bool,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub body: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: i64,
    pub event: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub body: Value,
}

/// Reads one framed message. Returns `Ok(None)` at end of input.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Message>> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return if length.is_none() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "end of input inside a message header",
                ))
            };
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue; // tolerate blank lines between messages
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("Content-Length")
        {
            let n = value
                .trim()
                .parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length"))?;
            length = Some(n);
        }
    }
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Writes one framed message and flushes.
pub fn write_message<W: Write>(writer: &mut W, message: &Message) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_round_trips_through_framing() {
        let msg = Message::Request(Request {
            seq: 1,
            command: "evaluate".into(),
            arguments: json!({"expression": "print s1"}),
        });
        let mut buf = Vec::new();
        write_message(&mut buf, &msg).unwrap();
        assert!(buf.starts_with(b"Content-Length: "));
        let mut reader = io::Cursor::new(buf);
        assert_eq!(read_message(&mut reader).unwrap(), Some(msg));
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn parses_dap_json() {
        let raw = r#"{"seq":3,"type":"response","request_seq":2,"success":true,"command":"threads","body":{"threads":[]}}"#;
        let msg: Message = serde_json::from_str(raw).unwrap();
        match msg {
            Message::Response(r) => {
                assert_eq!(r.request_seq, 2);
                assert!(r.success);
            }
            other => panic!("expected a response, got {other:?}"),
        }
    }
}
