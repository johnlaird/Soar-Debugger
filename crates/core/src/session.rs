//! A client session: turns protocol requests into kernel adapter calls.
//!
//! The skeleton handles the DAP requests needed to prove the wiring:
//! `initialize`, `threads` (one thread per agent), `evaluate` (a command
//! typed in the interaction window), `next` (step one decision),
//! `continue`, `pause` and `disconnect`.

use serde_json::{Value, json};

use crate::VERSION;
use crate::adapter::{AdapterError, KernelAdapter, RunUnit};
use crate::protocol::{Event, Message, Request, Response};

pub struct Session {
    adapter: Box<dyn KernelAdapter>,
    next_seq: i64,
    disconnected: bool,
}

impl Session {
    pub fn new(adapter: Box<dyn KernelAdapter>) -> Self {
        Self {
            adapter,
            next_seq: 1,
            disconnected: false,
        }
    }

    /// True once the client has sent `disconnect`.
    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    /// Handles one incoming message and returns the messages to send back:
    /// the response first, then any events.
    pub fn handle(&mut self, message: Message) -> Vec<Message> {
        match message {
            Message::Request(request) => self.handle_request(request),
            // Clients send only requests; ignore anything else.
            Message::Response(_) | Message::Event(_) => Vec::new(),
        }
    }

    fn handle_request(&mut self, req: Request) -> Vec<Message> {
        let mut events = Vec::new();
        let result = self.dispatch(&req, &mut events);
        let response = match result {
            Ok(body) => self.response(&req, true, None, body),
            Err(message) => self.response(&req, false, Some(message), Value::Null),
        };
        let mut out = vec![response];
        out.extend(
            events
                .into_iter()
                .map(|(event, body)| self.event(event, body)),
        );
        out
    }

    fn dispatch(
        &mut self,
        req: &Request,
        events: &mut Vec<(&'static str, Value)>,
    ) -> Result<Value, String> {
        match req.command.as_str() {
            "initialize" => {
                let info = self.adapter.kernel_info();
                events.push(("initialized", Value::Null));
                Ok(json!({
                    "supportsConfigurationDoneRequest": true,
                    "supportsStepBack": info.supports_step_back,
                    "supportsEvaluateForHovers": false,
                    "soar": { "coreVersion": VERSION, "kernel": info.name },
                }))
            }
            "configurationDone" => Ok(Value::Null),
            "threads" => {
                let agents = self.adapter.agents().map_err(err)?;
                let threads: Vec<Value> = agents
                    .iter()
                    .enumerate()
                    .map(|(i, name)| json!({ "id": i as i64 + 1, "name": name }))
                    .collect();
                Ok(json!({ "threads": threads }))
            }
            "evaluate" => {
                let agent = self.agent_arg(req)?;
                let expr = req
                    .arguments
                    .get("expression")
                    .and_then(Value::as_str)
                    .ok_or("evaluate needs an expression")?;
                let output = self.adapter.execute(&agent, expr).map_err(err)?;
                Ok(json!({ "result": output, "variablesReference": 0 }))
            }
            "next" | "stepIn" => {
                let agent = self.agent_arg(req)?;
                let decision = self.adapter.run(&agent, RunUnit::Decision).map_err(err)?;
                events.push(("stopped", stopped_body("step", decision)));
                Ok(Value::Null)
            }
            "continue" => {
                let agent = self.agent_arg(req)?;
                let decision = self.adapter.run(&agent, RunUnit::Forever).map_err(err)?;
                events.push(("stopped", stopped_body("pause", decision)));
                Ok(json!({ "allThreadsContinued": false }))
            }
            "pause" => {
                let agent = self.agent_arg(req)?;
                self.adapter.stop(&agent).map_err(err)?;
                Ok(Value::Null)
            }
            "disconnect" => {
                self.disconnected = true;
                Ok(Value::Null)
            }
            other => Err(format!("unsupported request: {other}")),
        }
    }

    /// The agent named by the request's `threadId`, or the first agent.
    fn agent_arg(&self, req: &Request) -> Result<String, String> {
        match req.arguments.get("threadId").and_then(Value::as_i64) {
            Some(id) => self.agent_for_thread(id),
            None => self.first_agent(),
        }
    }

    fn first_agent(&self) -> Result<String, String> {
        self.adapter
            .agents()
            .map_err(err)?
            .into_iter()
            .next()
            .ok_or_else(|| "the kernel has no agents".to_owned())
    }

    fn agent_for_thread(&self, id: i64) -> Result<String, String> {
        let agents = self.adapter.agents().map_err(err)?;
        usize::try_from(id - 1)
            .ok()
            .and_then(|i| agents.get(i).cloned())
            .ok_or_else(|| format!("no thread {id}"))
    }

    fn take_seq(&mut self) -> i64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    fn response(
        &mut self,
        req: &Request,
        success: bool,
        message: Option<String>,
        body: Value,
    ) -> Message {
        Message::Response(Response {
            seq: self.take_seq(),
            request_seq: req.seq,
            success,
            command: req.command.clone(),
            message,
            body,
        })
    }

    fn event(&mut self, event: &str, body: Value) -> Message {
        Message::Event(Event {
            seq: self.take_seq(),
            event: event.to_owned(),
            body,
        })
    }
}

fn stopped_body(reason: &str, decision: u64) -> Value {
    json!({
        "reason": reason,
        "threadId": 1,
        "allThreadsStopped": true,
        "soar": { "decision": decision },
    })
}

fn err(e: AdapterError) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::FakeKernel;

    fn request(seq: i64, command: &str, arguments: Value) -> Message {
        Message::Request(Request {
            seq,
            command: command.to_owned(),
            arguments,
        })
    }

    fn session() -> Session {
        Session::new(Box::new(FakeKernel::new()))
    }

    fn response(msg: &Message) -> &Response {
        match msg {
            Message::Response(r) => r,
            other => panic!("expected a response, got {other:?}"),
        }
    }

    #[test]
    fn initialize_reports_versions_and_sends_initialized() {
        let mut s = session();
        let out = s.handle(request(1, "initialize", json!({"adapterID": "soar"})));
        let r = response(&out[0]);
        assert!(r.success);
        assert_eq!(r.request_seq, 1);
        assert_eq!(r.body["soar"]["coreVersion"], VERSION);
        assert!(matches!(&out[1], Message::Event(e) if e.event == "initialized"));
    }

    #[test]
    fn evaluate_runs_a_command() {
        let mut s = session();
        let out = s.handle(request(2, "evaluate", json!({"expression": "print s1"})));
        assert_eq!(response(&out[0]).body["result"], "fake: print s1");
    }

    #[test]
    fn next_steps_one_decision_and_stops() {
        let mut s = session();
        let out = s.handle(request(3, "next", json!({"threadId": 1})));
        assert!(response(&out[0]).success);
        match &out[1] {
            Message::Event(e) => {
                assert_eq!(e.event, "stopped");
                assert_eq!(e.body["soar"]["decision"], 1);
            }
            other => panic!("expected stopped, got {other:?}"),
        }
    }

    #[test]
    fn unknown_request_fails_cleanly() {
        let mut s = session();
        let out = s.handle(request(4, "launchRockets", Value::Null));
        let r = response(&out[0]);
        assert!(!r.success);
        assert!(r.message.as_deref().unwrap().contains("launchRockets"));
    }

    #[test]
    fn sequence_numbers_increase() {
        let mut s = session();
        let a = s.handle(request(1, "threads", Value::Null));
        let b = s.handle(request(2, "threads", Value::Null));
        assert!(response(&b[0]).seq > response(&a[0]).seq);
    }
}
