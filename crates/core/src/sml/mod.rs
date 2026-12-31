//! The SML adapter: attaches to a Soar kernel over its socket protocol.
//!
//! This is the protocol the Java debugger uses, so it works with any Soar
//! 9.6 kernel that listens for connections (the default port is 12121) and
//! with Soar-Rust once its SML server is ready.
//!
//! The wire format: each message is a 4-byte big-endian length followed by
//! that many bytes of XML (see [`xml`]). The client sends calls and the
//! kernel answers each with a response that names the call's id in `ack`.
//! The kernel also sends calls of its own, one per event the client has
//! registered for, and blocks until the client acknowledges each; so the
//! reader thread acknowledges at once and hands the event on.
//!
//! Threads: a reader thread reads messages and acknowledges events; a
//! dispatch thread delivers responses and events in the order they arrived,
//! so the output of `run` follows the trace of that run. The dispatch thread
//! never waits on the kernel itself.
//!
//! Stepping back: Soar-Rust 0.0.7 and later have a `snapshot` command that
//! keeps copies of the agent by decision inside the kernel and restores one.
//! The adapter asks each agent whether it has the command; if it does,
//! snapshots are turned on (every
//! [`crate::embedded::SnapshotPolicy::every`] decisions) and
//! the kernel can step back as embedded Soar-Rust does.

pub mod trace_xml;
pub mod xml;

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use crate::adapter::{
    AdapterError, CommandOutput, KernelAdapter, KernelEvent, KernelInfo, Listener,
};
use xml::Element;

/// The port Soar kernels listen on unless told otherwise.
pub const DEFAULT_PORT: u16 = 12121;

/// Messages larger than this are refused as corrupt.
const MAX_MESSAGE: usize = 256 * 1024 * 1024;

/// The longest a trace event's acknowledgement waits for the event to be
/// handled (see `Inner::hold_acks`).
const HOLD_LIMIT: Duration = Duration::from_millis(100);

/// Kernel-wide events the adapter registers for.
const SYSTEM_EVENTS: [&str; 5] = [
    "system-start",
    "system-stop",
    "after-agent-created",
    "before-agent-destroyed",
    "before-shutdown",
];

type Reply = Result<Element, AdapterError>;

enum Incoming {
    Response(u64, Element),
    /// An event, with a channel to signal once it is handled when its
    /// acknowledgement waits for that.
    Event(Element, Option<mpsc::Sender<()>>),
    /// A response that could not be read, by the id of the request it answers.
    Unreadable(u64, String),
    Closed(String),
}

struct Inner {
    writer: Mutex<TcpStream>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    closed: Mutex<Option<String>>,
    listener: Mutex<Option<Listener>>,
    info: Mutex<KernelInfo>,
    /// Fast Execution is on.
    fast: AtomicBool,
    /// The debugger started the kernel's host program (`soar -l`), whose
    /// own console nobody reads.
    own_host: AtomicBool,
    /// A run is going on with the kernel's text output off; held while
    /// turning it off or on.
    quiet_run: Mutex<bool>,
    /// The agents have the `snapshot` command (None: not asked yet).
    snapshots: Mutex<Option<bool>>,
    /// How often the kernel takes snapshots, and how many it keeps.
    snapshot_policy: Mutex<(u64, usize)>,
    /// Breakpoints are set: each trace event is handled (and any stop it
    /// asks for sent) before it is acknowledged, so the kernel stops within
    /// a step of the hit rather than runs on while the debugger catches up.
    hold_acks: AtomicBool,
}

/// A connection to a kernel over SML.
/// The name the debugger gives its kernel connection: the Soar Java
/// Debugger's, which applications wait for after `Agent::SpawnDebugger`.
pub const DEBUGGER_CLIENT_NAME: &str = "java-debugger";

pub struct SmlAdapter {
    inner: Arc<Inner>,
}

impl SmlAdapter {
    /// Connects to a kernel listening at `host:port` and registers for the
    /// events the debugger needs.
    pub fn connect(host: &str, port: u16) -> Result<SmlAdapter, AdapterError> {
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(|e| AdapterError::Connect(format!("{host}:{port}: {e}")))?
            .next()
            .ok_or_else(|| AdapterError::Connect(format!("{host}:{port}: no address")))?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| AdapterError::Connect(format!("{host}:{port}: {e}")))?;
        Self::from_stream(stream)
    }

    /// Wraps an open stream to a kernel.
    pub fn from_stream(stream: TcpStream) -> Result<SmlAdapter, AdapterError> {
        // Every event is a round trip; without this, Nagle's algorithm and
        // delayed acknowledgements cost tens of milliseconds per event.
        stream
            .set_nodelay(true)
            .map_err(|e| AdapterError::Connect(e.to_string()))?;
        let reader = stream
            .try_clone()
            .map_err(|e| AdapterError::Connect(e.to_string()))?;
        let acker = stream
            .try_clone()
            .map_err(|e| AdapterError::Connect(e.to_string()))?;
        let inner = Arc::new(Inner {
            writer: Mutex::new(stream),
            // Ids we send and ids of our acknowledgements share one sequence.
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            closed: Mutex::new(None),
            listener: Mutex::new(None),
            info: Mutex::new(KernelInfo {
                name: "SML kernel".to_owned(),
                supports_step_back: false,
            }),
            fast: AtomicBool::new(false),
            own_host: AtomicBool::new(false),
            quiet_run: Mutex::new(false),
            hold_acks: AtomicBool::new(false),
            snapshots: Mutex::new(None),
            snapshot_policy: Mutex::new((50, 200)),
        });

        let (tx, rx) = mpsc::channel();
        {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("sml-reader".into())
                .spawn(move || read_loop(reader, acker, &inner, &tx))
                .map_err(|e| AdapterError::Connect(e.to_string()))?;
        }
        {
            let weak = Arc::downgrade(&inner);
            std::thread::Builder::new()
                .name("sml-dispatch".into())
                .spawn(move || dispatch_loop(&rx, &weak))
                .map_err(|e| AdapterError::Connect(e.to_string()))?;
        }

        let adapter = SmlAdapter { inner };
        adapter.handshake()?;
        Ok(adapter)
    }

    /// Marks the kernel's host program as the one the debugger started:
    /// its console is not read, so it is kept quiet during runs.
    pub fn own_host(&self) {
        self.inner.own_host.store(true, Ordering::SeqCst);
        self.inner.set_interrupt_check_rate();
    }

    /// Runs a command line as it is.
    fn execute_line(&self, agent: &str, command: &str) -> Result<CommandOutput, AdapterError> {
        let reply = self
            .inner
            .call("cmdline", true, &[("agent", agent), ("line", command)])?;
        let text = result_text(&reply);
        match reply.child("error") {
            Some(error) if text.is_empty() => Ok(CommandOutput::error(error.all_text())),
            Some(_) => Ok(CommandOutput::error(text)),
            None => Ok(CommandOutput::ok(text)),
        }
    }

    fn handshake(&self) -> Result<(), AdapterError> {
        if let Ok(reply) = self.inner.call("version", false, &[]) {
            let version = result_text(&reply);
            let version = version.trim();
            if !version.is_empty() {
                let name = if version.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    format!("Soar {version}")
                } else {
                    version.to_owned()
                };
                self.inner.info.lock().unwrap().name = name;
            }
        }
        for event in SYSTEM_EVENTS {
            // Older or partial kernels may not know every event.
            let _ = self
                .inner
                .call("register_for_event", false, &[("eventid", event)]);
        }
        for agent in self.agents()? {
            self.inner.register_trace(&agent)?;
            self.inner.setup_snapshots(&agent);
        }
        // Tells other clients who we are, once set up. Applications that
        // call `Agent::SpawnDebugger` wait for a connection named
        // "java-debugger" (sml_Names::kDebuggerClient) whose status is
        // "ready", so the debugger answers to the Java debugger's name. The
        // kernel rejects the call unless all three values are given.
        let _ = self.inner.call(
            "set_connection_info",
            false,
            &[
                ("name", DEBUGGER_CLIENT_NAME),
                ("status", "ready"),
                ("agent-status", "ready"),
            ],
        );
        Ok(())
    }

    /// How often the kernel takes snapshots (every `every` decisions, and
    /// where each run starts) and how many it keeps; sent to the agents now
    /// if they have the `snapshot` command.
    pub fn snapshot_policy(&self, every: u64, keep: usize) {
        *self.inner.snapshot_policy.lock().unwrap() = (every.max(1), keep.max(2));
        if *self.inner.snapshots.lock().unwrap() == Some(true)
            && let Ok(agents) = self.agents()
        {
            for agent in agents {
                self.inner.turn_on_snapshots(&agent);
            }
        }
    }
}

impl Inner {
    /// Whether a run's text output is turned off: always for a host
    /// program the debugger started, otherwise in Fast Execution.
    fn quiet_runs(&self) -> bool {
        self.own_host.load(Ordering::SeqCst) || self.fast.load(Ordering::SeqCst)
    }

    /// The kernel fires an interrupt-check event to its host program every
    /// 10 steps; the `soar` program's handler can then wait up to 5 ms,
    /// about 0.5 ms a decision. Stopping does not need it (the kernel reads
    /// the debugger's messages at every step), so it is made rare when the
    /// debugger started the host, or in Fast Execution.
    fn set_interrupt_check_rate(&self) {
        let rate = if self.quiet_runs() {
            "1000000000"
        } else {
            "10"
        };
        let _ = self.call("set_interrupt_check_rate", false, &[("value", rate)]);
    }

    fn check_open(&self) -> Result<(), AdapterError> {
        match &*self.closed.lock().unwrap() {
            Some(reason) => Err(AdapterError::Disconnected(reason.clone())),
            None => Ok(()),
        }
    }

    fn send(&self, xml: &str) -> io::Result<()> {
        let frame = frame(xml)?;
        let mut w = self.writer.lock().unwrap();
        w.write_all(&frame)?;
        w.flush()
    }

    /// Sends a call and waits for its response.
    fn call(&self, command: &str, raw: bool, args: &[(&str, &str)]) -> Reply {
        self.check_open()?;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(e) = self.send(&xml::call(id, command, raw, args)) {
            self.pending.lock().unwrap().remove(&id);
            return Err(AdapterError::Disconnected(e.to_string()));
        }
        let reply = rx
            .recv()
            .map_err(|_| AdapterError::Disconnected("connection closed".to_owned()))??;
        if command != "cmdline"
            && let Some(error) = reply.child("error")
        {
            let text = error.all_text();
            return Err(AdapterError::Command(text.trim().to_owned()));
        }
        Ok(reply)
    }

    fn register_trace(&self, agent: &str) -> Result<(), AdapterError> {
        self.call(
            "register_for_event",
            false,
            &[("eventid", "xml-trace-output"), ("agent", agent)],
        )?;
        // Commands of other programs; the debugger can do without them.
        let _ = self.call(
            "register_for_event",
            false,
            &[("eventid", "echo"), ("agent", agent)],
        );
        Ok(())
    }

    /// Asks the agent whether it has the `snapshot` command (Soar-Rust
    /// 0.0.7 and later) and, if so, turns snapshots on. The first agent's
    /// answer also names the kernel (`Soar-Rust 0.0.7`).
    fn setup_snapshots(&self, agent: &str) {
        let known = *self.snapshots.lock().unwrap();
        let has = match known {
            Some(has) => has,
            None => {
                let has = self.cmdline(agent, "snapshot").is_some_and(|(text, err)| {
                    !err && text.trim_start().starts_with("Snapshots are")
                });
                *self.snapshots.lock().unwrap() = Some(has);
                if let Some((text, false)) = self.cmdline(agent, "version")
                    && let Some(name) = soar_rust_name(&text)
                {
                    self.info.lock().unwrap().name = name;
                }
                if has {
                    self.info.lock().unwrap().supports_step_back = true;
                }
                has
            }
        };
        if has {
            self.turn_on_snapshots(agent);
        }
    }

    fn turn_on_snapshots(&self, agent: &str) {
        let (every, keep) = *self.snapshot_policy.lock().unwrap();
        let _ = self.cmdline(
            agent,
            &format!("snapshot --on --every {every} --keep {keep}"),
        );
    }

    /// A command line's text, and whether it failed.
    fn cmdline(&self, agent: &str, line: &str) -> Option<(String, bool)> {
        let reply = self
            .call("cmdline", true, &[("agent", agent), ("line", line)])
            .ok()?;
        Some((result_text(&reply), reply.child("error").is_some()))
    }

    fn emit(&self, event: KernelEvent) {
        let listener = self.listener.lock().unwrap().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    fn close(&self, reason: &str) {
        {
            let mut closed = self.closed.lock().unwrap();
            if closed.is_some() {
                return;
            }
            *closed = Some(reason.to_owned());
        }
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(AdapterError::Disconnected(reason.to_owned())));
        }
        let _ = self.writer.lock().unwrap().shutdown(Shutdown::Both);
        self.emit(KernelEvent::Disconnected(reason.to_owned()));
    }
}

fn result_text(reply: &Element) -> String {
    reply
        .child("result")
        .map(Element::all_text)
        .unwrap_or_default()
}

/// A message as it goes on the wire: its length, then its text, in one
/// buffer so it leaves in one write.
fn frame(xml: &str) -> io::Result<Vec<u8>> {
    let len = u32::try_from(xml.len()).map_err(io::Error::other)?;
    let mut buf = Vec::with_capacity(xml.len() + 4);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(xml.as_bytes());
    Ok(buf)
}

/// Asks the system to acknowledge what arrives at once rather than after
/// its delayed-acknowledgement timer.
///
/// Soar's kernel writes each message as two writes (the length, then the
/// text) on a socket that uses Nagle's algorithm, so the text waits until
/// the length is acknowledged. With delayed acknowledgements that costs about
/// 40 ms per event, which caps a traced run at about 25 decisions a second.
/// Linux can switch delayed acknowledgements off per socket (it has to be
/// asked again before each read); macOS and Windows cannot, so there the
/// fix belongs in the kernel (one write per message).
#[cfg(target_os = "linux")]
fn quick_ack(stream: &TcpStream) {
    let _ = socket2::SockRef::from(stream).set_tcp_quickack(true);
}

#[cfg(not(target_os = "linux"))]
fn quick_ack(_stream: &TcpStream) {}

fn read_frame(stream: &mut TcpStream) -> io::Result<Option<String>> {
    let mut len = [0u8; 4];
    quick_ack(stream);
    match stream.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("message of {len} bytes"),
        ));
    }
    let mut buf = vec![0; len];
    quick_ack(stream);
    stream.read_exact(&mut buf)?;
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn read_loop(
    mut stream: TcpStream,
    mut acker: TcpStream,
    inner: &Inner,
    tx: &mpsc::Sender<Incoming>,
) {
    let reason = loop {
        let text = match read_frame(&mut stream) {
            Ok(Some(text)) => text,
            Ok(None) => break "the kernel closed the connection".to_owned(),
            Err(e) => break e.to_string(),
        };
        let el = match Element::parse(&text) {
            Ok(el) => el,
            Err(e) => {
                // Not readable, even after replacing the characters XML
                // forbids. The kernel still waits for its acknowledgement
                // (or the debugger for its response), so give that, and say
                // what was lost rather than hang.
                let warning = format!(
                    "The debugger could not read a message from the kernel ({e}); it was skipped."
                );
                match xml::root_attr(&text, "doctype") {
                    Some("call") => {
                        if let Some(id) = xml::root_attr(&text, "id") {
                            let our_id = inner.next_id.fetch_add(1, Ordering::SeqCst);
                            let sent = frame(&xml::ack(our_id, id)).and_then(|f| {
                                let _guard = inner.writer.lock().unwrap();
                                acker.write_all(&f)
                            });
                            if sent.is_err() {
                                break "could not acknowledge an event".to_owned();
                            }
                        }
                    }
                    Some("response") => {
                        if let Some(ack) = xml::root_attr(&text, "ack").and_then(|a| a.parse().ok())
                        {
                            let _ = tx.send(Incoming::Unreadable(ack, e.clone()));
                        }
                    }
                    _ => {}
                }
                inner.emit(KernelEvent::Warning(warning));
                continue;
            }
        };
        match el.attr("doctype") {
            Some("response") => {
                if let Some(ack) = el.attr("ack").and_then(|a| a.parse().ok()) {
                    let _ = tx.send(Incoming::Response(ack, el));
                }
            }
            Some("call") => {
                // Acknowledge first: the kernel waits for this. With
                // breakpoints set, a trace event is handled first, but never
                // held for long.
                let held = inner.hold_acks.load(Ordering::SeqCst)
                    && el
                        .child("command")
                        .and_then(|c| c.arg("eventid"))
                        .is_some_and(|e| e == "xml-trace-output");
                let done = if held {
                    let (done_tx, done_rx) = mpsc::channel();
                    let _ = tx.send(Incoming::Event(el.clone(), Some(done_tx)));
                    Some(done_rx)
                } else {
                    None
                };
                if let Some(done_rx) = done {
                    let _ = done_rx.recv_timeout(HOLD_LIMIT);
                }
                if let Some(id) = el.attr("id") {
                    let our_id = inner.next_id.fetch_add(1, Ordering::SeqCst);
                    let sent = frame(&xml::ack(our_id, id)).and_then(|f| {
                        let _guard = inner.writer.lock().unwrap();
                        acker.write_all(&f)
                    });
                    if sent.is_err() {
                        break "could not acknowledge an event".to_owned();
                    }
                }
                if !held {
                    let _ = tx.send(Incoming::Event(el, None));
                }
            }
            _ => {}
        }
    };
    let _ = tx.send(Incoming::Closed(reason));
}

fn dispatch_loop(rx: &mpsc::Receiver<Incoming>, inner: &std::sync::Weak<Inner>) {
    while let Ok(msg) = rx.recv() {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        match msg {
            Incoming::Response(ack, el) => {
                if let Some(tx) = inner.pending.lock().unwrap().remove(&ack) {
                    let _ = tx.send(Ok(el));
                }
            }
            Incoming::Unreadable(ack, e) => {
                if let Some(tx) = inner.pending.lock().unwrap().remove(&ack) {
                    let _ = tx.send(Err(AdapterError::Command(format!(
                        "the kernel's answer could not be read: {e}"
                    ))));
                }
            }
            Incoming::Event(el, done) => {
                handle_event(&inner, &el);
                if let Some(done) = done {
                    let _ = done.send(());
                }
            }
            Incoming::Closed(reason) => {
                inner.close(&reason);
                return;
            }
        }
    }
}

fn handle_event(inner: &Arc<Inner>, el: &Element) {
    let Some(command) = el.child("command") else {
        return;
    };
    let agent = command.arg("agent").unwrap_or("").to_owned();
    match command.arg("eventid").unwrap_or("") {
        "xml-trace-output" => {
            if let Some(trace) = el.child("trace") {
                let items = trace_xml::parse_trace(trace);
                if !items.is_empty() {
                    inner.emit(KernelEvent::Trace { agent, items });
                }
            }
        }
        // The debugger's own commands are not echoed.
        "echo" if command.arg("self") != Some("true") => {
            let command = command.arg("message").unwrap_or("").to_owned();
            inner.emit(KernelEvent::CommandFromOther { agent, command });
        }
        "system-start" => inner.emit(KernelEvent::RunStarted),
        "system-stop" => inner.emit(KernelEvent::RunStopped),
        "after-agent-created" => {
            let name = command.arg("name").unwrap_or(&agent).to_owned();
            // Registering waits on the kernel, which this thread must not do.
            let inner2 = inner.clone();
            let name2 = name.clone();
            std::thread::spawn(move || {
                let _ = inner2.register_trace(&name2);
                inner2.setup_snapshots(&name2);
            });
            inner.emit(KernelEvent::AgentCreated(name));
        }
        "before-agent-destroyed" => {
            let name = command.arg("name").unwrap_or(&agent).to_owned();
            inner.emit(KernelEvent::AgentDestroyed(name));
        }
        "before-shutdown" => {
            inner.emit(KernelEvent::Disconnected("the kernel shut down".to_owned()));
        }
        _ => {}
    }
}

impl KernelAdapter for SmlAdapter {
    fn kernel_info(&self) -> KernelInfo {
        self.inner.info.lock().unwrap().clone()
    }

    fn set_listener(&self, listener: Listener) {
        *self.inner.listener.lock().unwrap() = Some(listener);
    }

    fn agents(&self) -> Result<Vec<String>, AdapterError> {
        let reply = self.inner.call("get_agent_list", false, &[])?;
        Ok(reply
            .child("result")
            .map(|r| {
                r.children
                    .iter()
                    .filter(|c| c.name == "name")
                    .map(|c| c.text.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn execute(&self, agent: &str, command: &str) -> Result<CommandOutput, AdapterError> {
        if !self.inner.quiet_runs() && !*self.inner.quiet_run.lock().unwrap() {
            return self.execute_line(agent, command);
        }
        // The kernel's text output goes to its print listeners (the host
        // program's console), each of which can cost a run up to 5 ms a
        // time; the debugger reads the XML trace instead. Commands need the
        // text, so it is off only while a run goes on, and back on for any
        // command sent meanwhile (the kernel runs it between steps).
        if !is_run_line(command) {
            let quiet = self.inner.quiet_run.lock().unwrap();
            if !*quiet {
                drop(quiet);
                return self.execute_line(agent, command);
            }
            let _ = self.execute_line(agent, "output callbacks on");
            let result = self.execute_line(agent, command);
            let _ = self.execute_line(agent, "output callbacks off");
            return result;
        }
        {
            let mut quiet = self.inner.quiet_run.lock().unwrap();
            let _ = self.execute_line(agent, "output callbacks off");
            *quiet = true;
        }
        let result = self.execute_line(agent, command);
        {
            let mut quiet = self.inner.quiet_run.lock().unwrap();
            let _ = self.execute_line(agent, "output callbacks on");
            *quiet = false;
        }
        result
    }

    /// Sent as it is, even mid-run with the text output off: it needs no
    /// output, and a breakpoint's stop should land as soon as it can.
    fn stop(&self, agent: &str) -> Result<(), AdapterError> {
        self.execute_line(agent, "stop-soar").map(|_| ())
    }

    /// Sends `stop-soar` without waiting for the answer, so it can be sent
    /// while a trace event is handled.
    fn request_stop(&self, agent: &str) -> bool {
        if self.inner.check_open().is_err() {
            return false;
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, _rx) = mpsc::channel();
        self.inner.pending.lock().unwrap().insert(id, tx);
        let xml = xml::call(
            id,
            "cmdline",
            true,
            &[("agent", agent), ("line", "stop-soar")],
        );
        if self.inner.send(&xml).is_err() {
            self.inner.pending.lock().unwrap().remove(&id);
            return false;
        }
        true
    }

    fn set_precise_stops(&self, on: bool) {
        self.inner.hold_acks.store(on, Ordering::SeqCst);
    }

    fn decision_count(&self, agent: &str) -> Result<u64, AdapterError> {
        let reply = self.inner.call(
            "get_run_state",
            true,
            &[("agent", agent), ("value", "decision")],
        )?;
        result_text(&reply)
            .trim()
            .parse()
            .map_err(|_| AdapterError::Command("bad decision count".to_owned()))
    }

    fn current_phase(&self, agent: &str) -> Result<Option<&'static str>, AdapterError> {
        let reply = self.inner.call(
            "get_run_state",
            true,
            &[("agent", agent), ("value", "phase")],
        )?;
        Ok(phase_from_sml(result_text(&reply).trim()))
    }

    fn create_agent(&self, name: &str) -> Result<(), AdapterError> {
        self.inner
            .call("create_agent", false, &[("name", name)])
            .map(|_| ())
    }

    /// The XML trace stays registered: with every trace setting off it
    /// carries only the agent's own printing (`write`) and messages.
    fn set_fast(&self, on: bool) -> Result<(), AdapterError> {
        self.inner.fast.store(on, Ordering::SeqCst);
        self.inner.set_interrupt_check_rate();
        Ok(())
    }

    /// Soar-Rust's `snapshot --restore`: the kernel copies back its latest
    /// snapshot at or before `decision` and runs on, silently, to its end.
    fn restore(&self, agent: &str, decision: u64) -> Result<u64, AdapterError> {
        if !self.inner.info.lock().unwrap().supports_step_back {
            return Err(AdapterError::Command(
                "this kernel cannot step back; it needs Soar-Rust 0.0.7 or later".to_owned(),
            ));
        }
        let out = self.execute_line(agent, &format!("snapshot --restore {decision}"))?;
        if out.is_error {
            return Err(AdapterError::Command(
                out.text.trim().trim_start_matches("snapshot: ").to_owned(),
            ));
        }
        out.text
            .trim()
            .parse()
            .map_err(|_| AdapterError::Command(format!("unexpected answer: {}", out.text.trim())))
    }

    fn snapshots(&self, agent: &str) -> Result<Vec<u64>, AdapterError> {
        if !self.inner.info.lock().unwrap().supports_step_back {
            return Ok(Vec::new());
        }
        let out = self.execute_line(agent, "snapshot --list")?;
        Ok(out
            .text
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect())
    }

    fn clients(&self) -> Vec<String> {
        let Ok(reply) = self.inner.call("get_connections", false, &[]) else {
            return Vec::new();
        };
        reply
            .child("result")
            .map(|r| {
                r.children
                    .iter()
                    .filter(|c| c.name == "connection")
                    .filter_map(|c| c.attr("name").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn disconnect(&self) {
        self.inner.close("closed by the debugger");
    }
}

/// `Soar-Rust 0.0.7` from an agent's `version` text (`Soar-Rust\nversion
/// 0.0.7\n...`); None for any other kernel.
fn soar_rust_name(version: &str) -> Option<String> {
    let mut lines = version.lines().map(str::trim);
    let product = lines.next()?;
    if !product.starts_with("Soar-Rust") {
        return None;
    }
    match lines.find_map(|l| l.strip_prefix("version ")) {
        Some(v) => Some(format!("{product} {}", v.trim())),
        None => Some(product.to_owned()),
    }
}

/// Whether a command line runs the agent.
fn is_run_line(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|t| matches!(t, "run" | "r" | "step" | "s" | "d" | "e"))
}

/// Soar's `smlPhase` number as the debugger's phase name.
fn phase_from_sml(n: &str) -> Option<&'static str> {
    match n.parse::<u32>().ok()? {
        0 => Some("input"),
        1 => Some("propose"),
        2 => Some("decide"),
        3 => Some("apply"),
        4 => Some("output"),
        _ => None,
    }
}

impl Drop for SmlAdapter {
    fn drop(&mut self) {
        self.inner.close("closed by the debugger");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A reader on one end of a local socket; the test plays the kernel on
    /// the other end.
    type Events = Arc<Mutex<Vec<KernelEvent>>>;

    fn reader_with_kernel() -> (TcpStream, mpsc::Receiver<Incoming>, Events) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (kernel, _) = listener.accept().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let listener: Listener = Arc::new(move |e| seen.lock().unwrap().push(e));
        let inner = Arc::new(Inner {
            writer: Mutex::new(ours.try_clone().unwrap()),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            closed: Mutex::new(None),
            listener: Mutex::new(Some(listener)),
            info: Mutex::new(KernelInfo {
                name: "test".to_owned(),
                supports_step_back: false,
            }),
            fast: AtomicBool::new(false),
            own_host: AtomicBool::new(false),
            quiet_run: Mutex::new(false),
            hold_acks: AtomicBool::new(false),
            snapshots: Mutex::new(None),
            snapshot_policy: Mutex::new((50, 200)),
        });
        let (tx, rx) = mpsc::channel();
        let reader_inner = inner.clone();
        let acker = ours.try_clone().unwrap();
        std::thread::spawn(move || read_loop(ours, acker, &reader_inner, &tx));
        (kernel, rx, events)
    }

    fn send(kernel: &mut TcpStream, xml: &str) {
        kernel.write_all(&frame(xml).unwrap()).unwrap();
    }

    fn receive(kernel: &mut TcpStream) -> Element {
        kernel
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        Element::parse(&read_frame(kernel).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn acknowledges_an_event_with_characters_xml_forbids() {
        let (mut kernel, rx, _) = reader_with_kernel();
        send(
            &mut kernel,
            "<sml doctype=\"call\" id=\"5\"><command name=\"xml\"><arg param=\"eventid\">xml-trace-output</arg><arg param=\"agent\">soar</arg></command><trace><message>\u{2}print #ID1</message></trace></sml>",
        );
        assert_eq!(receive(&mut kernel).attr("ack"), Some("5"));
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Incoming::Event(..))
        ));
    }

    #[test]
    fn acknowledges_an_unreadable_event_and_warns() {
        let (mut kernel, _rx, events) = reader_with_kernel();
        send(
            &mut kernel,
            "<sml doctype=\"call\" id=\"9\"><trace><<<</sml>",
        );
        assert_eq!(receive(&mut kernel).attr("ack"), Some("9"));
        // The warning follows the acknowledgement.
        let warned = || {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, KernelEvent::Warning(w) if w.contains("could not read")))
        };
        let start = std::time::Instant::now();
        while !warned() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(warned());
    }

    #[test]
    fn fails_a_request_whose_answer_is_unreadable() {
        let (mut kernel, rx, _) = reader_with_kernel();
        send(
            &mut kernel,
            "<sml doctype=\"response\" id=\"3\" ack=\"12\"><<<</sml>",
        );
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Incoming::Unreadable(12, _)) => {}
            _ => panic!("no unreadable response"),
        }
    }
}
