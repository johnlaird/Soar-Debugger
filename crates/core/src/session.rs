//! A client session: turns protocol requests into kernel adapter calls, and
//! kernel events into protocol events.
//!
//! Standard DAP requests keep their DAP meaning:
//!
//! | Request | Does |
//! | --- | --- |
//! | `initialize`, `configurationDone` | capabilities |
//! | `attach` `{host, port}` or `{kernel: "fake"}` | connects to a running kernel |
//! | `launch` `{soarPath, port, source}` | starts `soar -l` and attaches to it |
//! | `threads` | one thread per agent |
//! | `evaluate` `{expression, threadId, context}` | runs a command; `repl` context records it in the trace |
//! | `next` / `stepIn` / `stepOut` / `continue` | run one decision / one phase / until output / until stopped |
//! | `pause` | stops a run |
//! | `completions` | command, rule and identifier completion |
//! | `disconnect`, `terminate` | detaches (and stops a launched kernel) |
//!
//! The debugger's own requests start with `soar/`: `soar/run` (run N of a
//! unit), `soar/trace` (a window of a trace view), `soar/traceLocate`,
//! `soar/traceSearch`, `soar/traceExport`, `soar/traceClear`,
//! `soar/createAgent` and `soar/openFile`.
//!
//! State (stage 2): `soar/state` `{threadId, refresh}` (goal stack and
//! working memory, with WMEs added and removed since the previous stop at
//! an earlier decision), `soar/preferences` `{state}` (operator candidates
//! and their preferences), `soar/wmeSupport` `{id}` (o- or i-support and
//! the rule behind each WME of an identifier). The DAP requests
//! `stackTrace`, `scopes` and `variables` show the same goal stack and
//! working memory to any DAP client. Once a client has asked for state,
//! working memory is read at every stop, before `stopped` is sent.
//!
//! Rules (stage 3): `soar/rules`, `soar/rule`, `soar/whyNot`,
//! `soar/ruleEdit`, `soar/ruleBreak` and `soar/openInEditor`; see
//! [`rule_requests`]. What Visual Soar does to the agent arrives as
//! `soar/fromVisualSoar` events; see [`editor_requests`].
//!
//! Time (stage 4): `soar/history`, `soar/setRecording`, `soar/setFast`,
//! `soar/setBreakpoints`, `soar/breakpoints` and `soar/rerunTo`, and a
//! `decision` argument to `soar/state` for looking
//! back; see [`history_requests`]. While the history is recorded the kernel
//! traces decisions, firings and WME changes whatever the user's watch
//! level; the visible trace keeps only what that level shows.
//!
//! Stepping back (stage 6): `launch` with `kernel: "soar-rust"` runs
//! Soar-Rust in the debugger's process, which can restore earlier
//! decisions; `stepBack`, `reverseContinue`, `soar/restoreTo` and
//! `soar/snapshots`; see [`step_back`].
//!
//! Checkpoints: `soar/saveCheckpoint`, `soar/checkpointInfo`, and
//! `launch` with a `checkpoint`; see [`checkpoint_requests`].
//!
//! Events: `initialized`, `capabilities`, `continued`, `stopped` (with `soar.decisions` per
//! thread), `thread`, `output`, `terminated`, and `soar/traceChanged`
//! (sent at most every 50 ms per agent while its trace grows).
//!
//! Requests that run the kernel answer at once and run on a thread of their
//! own, so `pause` and other requests are served while the kernel runs.

mod checkpoint_requests;
mod datamap_requests;
mod editor_requests;
mod history_requests;
mod memory_requests;
mod rule_requests;
mod step_back;

pub use memory_requests::default_summaries_dir;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::VERSION;
use crate::adapter::{
    AdapterError, CommandOutput, FakeKernel, KernelAdapter, KernelEvent, RunRequest, RunUnit,
};
use crate::breakpoints::{Breakpoints, Hit};
use crate::checkpoint::Journal;
use crate::datamap::{Checker, Datamap, Tested};
use crate::history::{self, History, TraceSettings};
use crate::launch::LaunchedKernel;
use crate::protocol::{Event, Message, Request, Response};
use crate::sml::{DEFAULT_PORT, SmlAdapter};
use crate::state::{
    self, IdNumbers, Snapshot, WmView, parse_operator_preferences, parse_stack, parse_wme_support,
    parse_wmes,
};
use crate::trace::{
    SearchBy, TraceItem, TraceKind, TraceRecord, TraceStore, ViewRow, ViewSpec, is_identifier,
};

/// Receives the messages a session sends on its own (events).
pub type Sink = Arc<dyn Fn(Message) + Send + Sync>;

/// How often trace growth is reported.
const TRACE_NOTIFY_INTERVAL: Duration = Duration::from_millis(50);
/// The most trace rows one `soar/trace` request returns.
const MAX_WINDOW: u64 = 5_000;

/// Commands that take a rule name, for completion.
const RULE_COMMANDS: [&str; 12] = [
    "print",
    "p",
    "excise",
    "ex",
    "matches",
    "firing-counts",
    "fc",
    "pbreak",
    "pwatch",
    "pw",
    "production",
    "explain",
];

/// Soar 9.6's commands and common aliases, used for completion until the
/// kernel's own list has been read.
const DEFAULT_COMMANDS: [&str; 46] = [
    "alias",
    "cd",
    "chunk",
    "debug",
    "decide",
    "dirs",
    "echo",
    "epmem",
    "explain",
    "file-system",
    "gp",
    "help",
    "load",
    "ls",
    "output",
    "popd",
    "preferences",
    "print",
    "production",
    "pushd",
    "pwd",
    "rl",
    "run",
    "save",
    "smem",
    "soar",
    "sp",
    "stats",
    "svs",
    "trace",
    "visualize",
    "wm",
    "excise",
    "firing-counts",
    "init-soar",
    "interrupt",
    "matches",
    "pbreak",
    "source",
    "step",
    "stop-soar",
    "watch",
    "wmes",
    "srand",
    "select",
    "exit",
];

struct AgentThread {
    id: i64,
    name: String,
    trace: TraceStore,
    dirty: bool,
    /// The last view computed, valid while the trace length is unchanged.
    view_cache: Option<(ViewSpec, u64, Arc<Vec<ViewRow>>)>,
    /// Working memory at the latest stop, and at the stop before it (an
    /// earlier decision), which change marks are measured from.
    snapshot: Option<Snapshot>,
    previous: Option<Snapshot>,
    /// The decision history (stage 4).
    history: History,
    /// The trace settings the user chose, which decide what the visible
    /// trace shows; `None` until read from the kernel.
    user_trace: Option<TraceSettings>,
    /// Set when a command may have changed working memory since the last
    /// keyframe, so one is taken before the next run.
    wm_dirty: bool,
    /// Working memory was not read at the last stop (the agent was not
    /// shown, or another run had started), so the snapshot may be old.
    snapshot_stale: bool,
    /// The result text of the last run, and whether it was an error.
    last_run: Option<(String, bool)>,
    /// RL values sampled at stops (stage 5).
    rl_series: Vec<RlSample>,
    /// What the debugger has done to the agent since it created it, for
    /// checkpoints; `None` for an agent it found in an attached kernel.
    journal: Option<Journal>,
    /// Kernel time, firings and token memory sampled at stops, for the
    /// Statistics graphs.
    perf_series: Vec<PerfSample>,
    /// Each decision's live rete tokens, from the kernel's per-cycle table
    /// (`stats --track`; Soar-Rust), for the Statistics graph.
    token_series: Vec<(u64, u64)>,
    /// Whether the kernel is counting tokens in that table.
    token_track: TokenTrack,
    /// Checks working memory against the Visual Soar datamap, once one is
    /// loaded.
    datamap: Option<Checker>,
    /// Rules entered with `sp` since their file was sourced, by name: their
    /// text may differ from the file's.
    entered: HashMap<String, String>,
}

/// What the kernel's statistics said at a stop.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PerfSample {
    decision: u64,
    /// Kernel CPU time so far, in seconds.
    kernel_time: f64,
    /// Rule firings so far.
    firings: u64,
    /// Bytes in the rete's token memory pool (`stats -m`), where the
    /// kernel reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    token_bytes: Option<u64>,
}

/// RL rule values at a decision.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct RlSample {
    decision: u64,
    values: Vec<(String, f64)>,
}

impl AgentThread {
    fn view(&mut self, spec: &ViewSpec) -> Arc<Vec<ViewRow>> {
        let len = self.trace.len();
        if let Some((cached, cached_len, rows)) = &self.view_cache
            && cached == spec
            && *cached_len == len
        {
            return rows.clone();
        }
        let rows = Arc::new(self.trace.view(spec));
        self.view_cache = Some((spec.clone(), len, rows.clone()));
        rows
    }
}

#[derive(Default)]
struct State {
    adapter: Option<Arc<dyn KernelAdapter>>,
    launched: Option<LaunchedKernel>,
    threads: Vec<AgentThread>,
    next_thread_id: i64,
    running: bool,
    stop_reason: &'static str,
    /// Command names from the kernel's `help` and `alias`, read once.
    commands: Option<Vec<String>>,
    /// Set once a client asks for state: working memory is then read at
    /// every stop, so changes can be marked.
    watch_state: bool,
    /// The agent whose state a client last asked for: the one being shown.
    /// At a stop only its working memory is read; the others' is read when
    /// a client asks for it. None until a client asks: then every agent's.
    shown: Option<i64>,
    /// Numbers for identifiers, for DAP `variablesReference`s.
    ids: IdNumbers,
    /// Source files of rules, remembered for rules since edited at the
    /// prompt (the kernel then reports no file).
    rule_files: HashMap<String, String>,
    /// Rules found in source files, by path.
    scanned: HashMap<String, rule_requests::ScannedFile>,
    /// Files sourced through the debugger, in order. Read for rules' files
    /// on kernels whose `print` cannot name them.
    sourced: Vec<PathBuf>,
    /// Whether the decision history is recorded (on unless turned off).
    not_recording: bool,
    /// Where history files go; empty for the default.
    history_dir: PathBuf,
    editors: editor_requests::Editors,
    breakpoints: Breakpoints,
    /// Hits since the run started, and whether a stop was asked for.
    hits: Vec<Hit>,
    stopping: bool,
    /// Counts runs, so a stop asked for by a breakpoint in one run cannot
    /// stop the next if it arrives late.
    run_gen: u64,
    /// Set once a client asks for RL values: they are then sampled at
    /// every stop.
    rl_watch: bool,
    /// Fast Execution: the kernel traces nothing and sends no trace events,
    /// so nothing is recorded and breakpoints do not apply; a run goes about
    /// as fast as the kernel alone.
    fast: bool,
    /// The kind of kernel the debugger started (`csoar` or `soar-rust`), whose agents can be checkpointed; `None` when
    /// attached.
    started: Option<&'static str>,
    /// Set while a checkpoint is replayed: the kernel's trace and run
    /// events are not shown.
    replaying: bool,
    /// The Visual Soar datamap working memory is checked against, and what
    /// the project's rules test.
    datamap: Option<(Arc<Datamap>, Arc<Tested>)>,
}

impl State {
    fn thread_by_name(&mut self, name: &str) -> &mut AgentThread {
        if let Some(i) = self.threads.iter().position(|t| t.name == name) {
            return &mut self.threads[i];
        }
        self.next_thread_id += 1;
        let history_dir = self.history_dir();
        self.threads.push(AgentThread {
            id: self.next_thread_id,
            name: name.to_owned(),
            trace: TraceStore::new(),
            dirty: false,
            view_cache: None,
            snapshot: None,
            previous: None,
            history: History::new(&history_dir, name),
            user_trace: None,
            wm_dirty: false,
            snapshot_stale: false,
            last_run: None,
            rl_series: Vec::new(),
            journal: None,
            perf_series: Vec::new(),
            token_series: Vec::new(),
            token_track: TokenTrack::Unknown,
            datamap: self.datamap.as_ref().map(|_| Checker::new()),
            entered: HashMap::new(),
        });
        self.threads.last_mut().expect("just pushed")
    }

    fn thread(&mut self, id: i64) -> Option<&mut AgentThread> {
        self.threads.iter_mut().find(|t| t.id == id)
    }

    fn history_dir(&self) -> PathBuf {
        if self.history_dir.as_os_str().is_empty() {
            History::default_dir()
        } else {
            self.history_dir.clone()
        }
    }

    /// Whether the history is being recorded: the user wants it and Fast
    /// Execution is off.
    fn recording(&self) -> bool {
        !self.not_recording && !self.fast
    }

    /// Whether the kernel must trace more than the user asked for.
    fn needs_kernel_trace(&self) -> bool {
        self.recording() || self.breakpoints.any_enabled() || self.datamap.is_some()
    }

    /// The settings to give the kernel for an agent whose user settings are
    /// `user`: none at all during Fast Execution, else the user's plus what
    /// recording and breakpoints need.
    fn kernel_trace(&self, user: TraceSettings) -> TraceSettings {
        if self.fast {
            TraceSettings::default()
        } else if self.datamap.is_some() {
            // Checking needs preferences too, to tell which rule made a WME.
            user.with(TraceSettings {
                preferences: true,
                ..TraceSettings::RECORDING
            })
        } else if self.needs_kernel_trace() {
            user.with(TraceSettings::RECORDING)
        } else {
            user
        }
    }
}

struct Shared {
    sink: Sink,
    seq: AtomicI64,
    disconnected: AtomicBool,
    state: Mutex<State>,
    /// Held while token tracking is read, paused or resumed, so that a stop
    /// and a switch to Fast Execution don't undo each other. Taken before
    /// `state`, never while holding it.
    token_work: Mutex<()>,
}

/// How far the kernel's per-cycle table (`stats --track`) is counting an
/// agent's rete tokens for the Statistics graph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenTrack {
    /// Not asked yet; asked before the first run.
    Unknown,
    /// The kernel doesn't count tokens, or the user turned tracking off.
    Off,
    /// Counting.
    On,
    /// The kernel can count, but Fast Execution has stopped it.
    Paused,
}

/// One client's session.
#[derive(Clone)]
pub struct Session {
    shared: Arc<Shared>,
}

type Outcome = Result<Value, String>;

impl Session {
    /// A session with no kernel; the client attaches or launches one.
    pub fn new(sink: Sink) -> Self {
        let shared = Arc::new(Shared {
            sink,
            seq: AtomicI64::new(1),
            disconnected: AtomicBool::new(false),
            state: Mutex::new(State::default()),
            token_work: Mutex::new(()),
        });
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("trace-notify".into())
            .spawn(move || notify_loop(&weak))
            .expect("start the trace notifier");
        Self { shared }
    }

    /// A session already attached to `adapter`, for tests and embedding.
    pub fn with_adapter(adapter: Arc<dyn KernelAdapter>, sink: Sink) -> Result<Self, String> {
        let session = Self::new(sink);
        session.install(adapter, None).map_err(|e| e.to_string())?;
        Ok(session)
    }

    /// True once the client has sent `disconnect`.
    pub fn is_disconnected(&self) -> bool {
        self.shared.disconnected.load(Ordering::SeqCst)
    }

    /// Handles one incoming message and returns the messages to send back:
    /// the response first, then any events it caused at once. Later events
    /// go to the sink.
    pub fn handle(&self, message: Message) -> Vec<Message> {
        match message {
            Message::Request(request) => self.handle_request(request),
            // Clients send only requests; ignore anything else.
            Message::Response(_) | Message::Event(_) => Vec::new(),
        }
    }

    /// Sends `soar/traceChanged` for every trace that grew since the last one.
    pub fn flush_trace_events(&self) {
        self.shared.flush_trace_events();
    }

    fn handle_request(&self, req: Request) -> Vec<Message> {
        let mut events = Vec::new();
        let result = self.dispatch(&req, &mut events);
        let response = match result {
            Ok(body) => self.shared.response(&req, true, None, body),
            Err(message) => self
                .shared
                .response(&req, false, Some(message), Value::Null),
        };
        let mut out = vec![response];
        out.extend(
            events
                .into_iter()
                .map(|(event, body)| self.shared.event(event, body)),
        );
        out
    }

    fn adapter(&self) -> Result<Arc<dyn KernelAdapter>, String> {
        self.shared
            .state
            .lock()
            .unwrap()
            .adapter
            .clone()
            .ok_or_else(|| "not attached to a kernel".to_owned())
    }

    /// The agent named by the request's `threadId`, or the first agent.
    fn agent_arg(&self, req: &Request) -> Result<(i64, String), String> {
        let state = self.shared.state.lock().unwrap();
        let thread = match req.arguments.get("threadId").and_then(Value::as_i64) {
            Some(id) => state.threads.iter().find(|t| t.id == id),
            None => state.threads.first(),
        };
        thread
            .map(|t| (t.id, t.name.clone()))
            .ok_or_else(|| match req.arguments.get("threadId") {
                Some(id) => format!("no thread {id}"),
                None => "the kernel has no agents".to_owned(),
            })
    }

    fn dispatch(&self, req: &Request, events: &mut Vec<(&'static str, Value)>) -> Outcome {
        let args = &req.arguments;
        match req.command.as_str() {
            "initialize" => {
                events.push(("initialized", Value::Null));
                let kernel = self
                    .shared
                    .state
                    .lock()
                    .unwrap()
                    .adapter
                    .as_ref()
                    .map(|a| a.kernel_info());
                Ok(json!({
                    "supportsConfigurationDoneRequest": true,
                    "supportsStepBack": kernel.as_ref().is_some_and(|k| k.supports_step_back),
                    "supportsEvaluateForHovers": true,
                    "supportsCompletionsRequest": true,
                    "supportsTerminateRequest": true,
                    "completionTriggerCharacters": [" "],
                    "soar": {
                        "coreVersion": VERSION,
                        "kernel": kernel.map(|k| k.name),
                    },
                }))
            }
            "configurationDone" => Ok(Value::Null),
            "attach" => {
                let adapter: Arc<dyn KernelAdapter> =
                    if args.get("kernel").and_then(Value::as_str) == Some("fake") {
                        Arc::new(FakeKernel::new())
                    } else {
                        let host = args
                            .get("host")
                            .and_then(Value::as_str)
                            .unwrap_or("127.0.0.1");
                        let port = port_arg(args)?.unwrap_or(DEFAULT_PORT);
                        Arc::new(SmlAdapter::connect(host, port).map_err(|e| e.to_string())?)
                    };
                self.install(adapter, None).map_err(|e| e.to_string())
            }
            "launch" if args.get("checkpoint").is_some() => self.launch_checkpoint(req),
            "launch"
                if matches!(
                    args.get("kernel").and_then(Value::as_str),
                    Some("soar-rust")
                ) =>
            {
                self.launch_soar_rust(req)
            }
            "launch" => {
                let soar = args
                    .get("soarPath")
                    .and_then(Value::as_str)
                    .unwrap_or("soar");
                let launched =
                    LaunchedKernel::start(soar, port_arg(args)?).map_err(|e| e.to_string())?;
                // A kernel that has just started listening can still drop the
                // first connection (it is busy with the launcher's probe), so
                // try a few times.
                let mut tries = 0;
                let adapter = loop {
                    match SmlAdapter::connect("127.0.0.1", launched.port) {
                        Ok(a) => break a,
                        Err(e) if tries >= 5 => return Err(e.to_string()),
                        Err(_) => {
                            tries += 1;
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    }
                };
                adapter.own_host();
                let mut body = self
                    .install(Arc::new(adapter), Some(launched))
                    .map_err(|e| e.to_string())?;
                self.start_journals("csoar");
                body["soar"]["checkpoints"] = json!(true);
                self.source_files(req)?;
                Ok(body)
            }
            "threads" => {
                let state = self.shared.state.lock().unwrap();
                let threads: Vec<Value> = state
                    .threads
                    .iter()
                    .map(|t| json!({ "id": t.id, "name": t.name }))
                    .collect();
                Ok(json!({ "threads": threads }))
            }
            "evaluate" => {
                let (_, agent) = self.agent_arg(req)?;
                let expr = args
                    .get("expression")
                    .and_then(Value::as_str)
                    .ok_or("evaluate needs an expression")?;
                let context = args
                    .get("context")
                    .and_then(Value::as_str)
                    .unwrap_or("repl");
                let out = self
                    .run_command(&agent, expr, context == "repl")
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "result": out.text,
                    "variablesReference": 0,
                    "soar": { "isError": out.is_error },
                }))
            }
            "next" => self.start_run(req, RunRequest::new(RunUnit::Decision, 1), "step"),
            "stepIn" => self.start_run(req, RunRequest::new(RunUnit::Phase, 1), "step"),
            "stepOut" => self.start_run(req, RunRequest::new(RunUnit::Output, 1), "step"),
            "continue" => {
                let mut run = RunRequest::new(RunUnit::Forever, 0);
                run.only_this_agent =
                    args.get("singleThread").and_then(Value::as_bool) == Some(true);
                self.start_run(req, run, "pause")?;
                Ok(json!({ "allThreadsContinued": !run.only_this_agent }))
            }
            "soar/run" => {
                let unit = match args
                    .get("unit")
                    .and_then(Value::as_str)
                    .unwrap_or("decision")
                {
                    "phase" => RunUnit::Phase,
                    "decision" => RunUnit::Decision,
                    "output" => RunUnit::Output,
                    "forever" => RunUnit::Forever,
                    other => return Err(format!("unknown run unit: {other}")),
                };
                let count = args.get("count").and_then(Value::as_u64).unwrap_or(1);
                let mut run = RunRequest::new(unit, count);
                run.only_this_agent =
                    args.get("onlyThisAgent").and_then(Value::as_bool) == Some(true);
                let reason = if unit == RunUnit::Forever {
                    "pause"
                } else {
                    "step"
                };
                self.start_run(req, run, reason)
            }
            "pause" => {
                let (_, agent) = self.agent_arg(req)?;
                let adapter = self.adapter()?;
                self.shared.state.lock().unwrap().stop_reason = "pause";
                adapter.stop(&agent).map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            "completions" => self.completions(req),
            "soar/trace" => {
                let (id, _) = self.agent_arg(req)?;
                let spec = view_arg(args)?;
                let count = args
                    .get("count")
                    .and_then(Value::as_u64)
                    .unwrap_or(200)
                    .min(MAX_WINDOW);
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread(id).ok_or("no such thread")?;
                let rows = thread.view(&spec);
                let total = rows.len() as u64;
                // Without a start, return the end of the view.
                let start = args
                    .get("start")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(|| total.saturating_sub(count))
                    .min(total);
                let end = (start + count).min(total);
                let window: Vec<Value> = rows[start as usize..end as usize]
                    .iter()
                    .filter_map(|row| {
                        thread
                            .trace
                            .get(row.index)
                            .map(|record| row_json(record, row))
                    })
                    .collect();
                Ok(json!({
                    "total": total,
                    "length": thread.trace.len(),
                    "decision": thread.trace.current_decision(),
                    "start": start,
                    "rows": window,
                    // The user's own watch settings, which the trace's
                    // watch pane shows and changes.
                    "userTrace": thread.user_trace,
                }))
            }
            "soar/traceLocate" => {
                let (id, _) = self.agent_arg(req)?;
                let spec = view_arg(args)?;
                let index = args
                    .get("index")
                    .and_then(Value::as_u64)
                    .ok_or("traceLocate needs an index")?;
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread(id).ok_or("no such thread")?;
                let rows = thread.view(&spec);
                let row = rows.binary_search_by_key(&index, |r| r.index).ok();
                Ok(json!({ "row": row }))
            }
            "soar/traceSearch" => {
                #[derive(Deserialize, Default)]
                #[serde(rename_all = "camelCase", default)]
                struct SearchArgs {
                    query: String,
                    by: SearchBy,
                    from: Option<u64>,
                    backwards: bool,
                    view: ViewSpec,
                }
                let (id, _) = self.agent_arg(req)?;
                let a: SearchArgs =
                    serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread(id).ok_or("no such thread")?;
                let result =
                    thread
                        .trace
                        .search(&a.query, a.by, &a.view.kinds, a.from, a.backwards);
                // Headers folded over the hit, which the client unfolds by
                // toggling them, and the hit's row in the view once they are.
                let unfold = thread
                    .trace
                    .folded_ancestors(&result.ancestors, &a.view.fold);
                let mut spec = a.view.clone();
                for i in &unfold {
                    match spec.fold.toggled.iter().position(|t| t == i) {
                        Some(p) => {
                            spec.fold.toggled.remove(p);
                        }
                        None => spec.fold.toggled.push(*i),
                    }
                }
                let row = result.index.and_then(|index| {
                    thread
                        .view(&spec)
                        .binary_search_by_key(&index, |r| r.index)
                        .ok()
                });
                let mut body = serde_json::to_value(result).map_err(|e| e.to_string())?;
                body["unfold"] = json!(unfold);
                body["row"] = json!(row);
                Ok(body)
            }
            "soar/traceExport" => {
                let (id, agent) = self.agent_arg(req)?;
                let spec = view_arg(args)?;
                let text = {
                    let mut state = self.shared.state.lock().unwrap();
                    let thread = state.thread(id).ok_or("no such thread")?;
                    let rows = thread.view(&spec);
                    thread.trace.export(&rows)
                };
                let lines = text.lines().count();
                match args.get("path").and_then(Value::as_str) {
                    Some(path) => {
                        std::fs::write(path, &text).map_err(|e| format!("{path}: {e}"))?;
                        Ok(json!({ "path": path, "lines": lines }))
                    }
                    None if args.get("returnText").and_then(Value::as_bool) == Some(true) => {
                        Ok(json!({ "text": text, "lines": lines }))
                    }
                    None => {
                        let path = default_export_path(&agent);
                        std::fs::write(&path, &text).map_err(|e| format!("{path}: {e}"))?;
                        Ok(json!({ "path": path, "lines": lines }))
                    }
                }
            }
            "soar/traceClear" => {
                let (id, _) = self.agent_arg(req)?;
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread(id).ok_or("no such thread")?;
                thread.trace = TraceStore::new();
                thread.view_cache = None;
                thread.dirty = true;
                Ok(Value::Null)
            }
            "soar/createAgent" => {
                let name = args
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| !n.trim().is_empty())
                    .ok_or("createAgent needs a name")?;
                self.adapter()?
                    .create_agent(name)
                    .map_err(|e| e.to_string())?;
                let id = self.shared.state.lock().unwrap().thread_by_name(name).id;
                self.start_journal(name, None);
                Ok(json!({ "threadId": id }))
            }
            "soar/state" => {
                let (id, agent) = self.agent_arg(req)?;
                if let Some(d) = args.get("decision").and_then(Value::as_u64) {
                    return self.state_at(id, d);
                }
                let per_decision = args.get("marks").and_then(Value::as_str) == Some("decision");
                let refresh = args
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (have, stale, running) = {
                    let mut state = self.shared.state.lock().unwrap();
                    state.watch_state = true;
                    state.shown = Some(id);
                    let running = state.running;
                    let thread = state.thread(id);
                    (
                        thread.as_ref().is_some_and(|t| t.snapshot.is_some()),
                        thread.as_ref().is_some_and(|t| t.snapshot_stale),
                        running,
                    )
                };
                // An old snapshot is read again once the agent is stopped;
                // while it runs, reading would wait for the run to end.
                if refresh || !have || (stale && !running) {
                    self.shared
                        .refresh_state(&agent)
                        .map_err(|e| e.to_string())?;
                }
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread(id).ok_or("the agent is gone")?;
                let snapshot = thread.snapshot.as_ref().ok_or("no working memory read")?;
                if per_decision {
                    let snapshot = snapshot.clone();
                    return history_requests::view_with_decision_marks(thread, snapshot);
                }
                let view = WmView::new(snapshot, thread.previous.as_ref());
                Ok(serde_json::to_value(view).map_err(|e| e.to_string())?)
            }
            "soar/preferences" => {
                let (_, agent) = self.agent_arg(req)?;
                let goal = args
                    .get("state")
                    .and_then(Value::as_str)
                    .filter(|s| state::is_identifier(s))
                    .ok_or("soar/preferences needs a state identifier")?;
                let out = self
                    .adapter()?
                    .execute(&agent, &format!("preferences {goal} operator --names"))
                    .map_err(|e| e.to_string())?;
                if out.is_error {
                    return Err(out.text);
                }
                Ok(json!({ "state": goal, "candidates": parse_operator_preferences(&out.text) }))
            }
            "soar/wmeSupport" => {
                let (thread_id, agent) = self.agent_arg(req)?;
                let id = args
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| state::is_identifier(s))
                    .ok_or("soar/wmeSupport needs an identifier")?;
                let attrs: Vec<String> = {
                    let mut state = self.shared.state.lock().unwrap();
                    let mut attrs: Vec<String> = state
                        .thread(thread_id)
                        .and_then(|t| t.snapshot.as_ref())
                        .map(|s| {
                            s.wmes
                                .iter()
                                .filter(|w| w.id == id && !w.acceptable)
                                .map(|w| w.attr.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    attrs.sort();
                    attrs.dedup();
                    attrs
                };
                let adapter = self.adapter()?;
                let mut support = Vec::new();
                for attr in attrs {
                    let out = adapter
                        .execute(&agent, &format!("preferences {id} {attr} --names"))
                        .map_err(|e| e.to_string())?;
                    support.extend(parse_wme_support(&out.text));
                }
                Ok(json!({ "id": id, "support": support }))
            }
            "stackTrace" => {
                let (id, agent) = self.agent_arg(req)?;
                let have = self
                    .shared
                    .state
                    .lock()
                    .unwrap()
                    .thread(id)
                    .is_some_and(|t| t.snapshot.is_some());
                if !have {
                    self.shared
                        .refresh_state(&agent)
                        .map_err(|e| e.to_string())?;
                }
                let mut state = self.shared.state.lock().unwrap();
                let stack = state
                    .thread(id)
                    .and_then(|t| t.snapshot.as_ref())
                    .map(|s| s.stack.clone())
                    .unwrap_or_default();
                let frames: Vec<Value> = stack
                    .iter()
                    .rev()
                    .map(|g| {
                        let mut name = g.id.clone();
                        if let Some(i) = &g.impasse {
                            name.push_str(&format!(" ({i})"));
                        }
                        if let Some(o) = &g.operator {
                            name.push_str(&format!(" · {} ({})", o.id, o.name));
                        }
                        json!({ "id": state.ids.number(&g.id), "name": name, "line": 0, "column": 0 })
                    })
                    .collect();
                Ok(json!({ "stackFrames": frames, "totalFrames": frames.len() }))
            }
            "scopes" => {
                let frame = args
                    .get("frameId")
                    .and_then(Value::as_i64)
                    .ok_or("scopes needs a frameId")?;
                let state = self.shared.state.lock().unwrap();
                let id = state.ids.id(frame).ok_or("no such frame")?;
                Ok(json!({ "scopes": [{
                    "name": format!("State {id}"),
                    "variablesReference": frame,
                    "expensive": false,
                }]}))
            }
            "variables" => {
                let reference = args
                    .get("variablesReference")
                    .and_then(Value::as_i64)
                    .ok_or("variables needs a variablesReference")?;
                let (thread_id, _) = self.agent_arg(req)?;
                let mut state = self.shared.state.lock().unwrap();
                let id = state
                    .ids
                    .id(reference)
                    .ok_or("no such reference")?
                    .to_owned();
                let wmes = state
                    .thread(thread_id)
                    .and_then(|t| t.snapshot.as_ref())
                    .map(|s| s.wmes.clone())
                    .unwrap_or_default();
                let has_children: std::collections::HashSet<&str> =
                    wmes.iter().map(|w| w.id.as_str()).collect();
                let vars: Vec<Value> = state::children(&wmes, &id)
                    .into_iter()
                    .map(|w| {
                        let reference = if has_children.contains(w.value.as_str()) {
                            state.ids.number(&w.value)
                        } else {
                            0
                        };
                        let value = if w.acceptable {
                            format!("{} +", w.value)
                        } else {
                            w.value.clone()
                        };
                        json!({
                            "name": format!("^{}", w.attr),
                            "value": value,
                            "variablesReference": reference,
                            "soar": { "timetag": w.timetag },
                        })
                    })
                    .collect();
                Ok(json!({ "variables": vars }))
            }
            "soar/openFile" => {
                let path = args
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or("openFile needs a path")?;
                open_with_system(path)?;
                Ok(Value::Null)
            }
            "disconnect" | "terminate" => {
                self.shared.disconnected.store(true, Ordering::SeqCst);
                let (adapter, launched) = {
                    let mut state = self.shared.state.lock().unwrap();
                    (state.adapter.take(), state.launched.take())
                };
                if let Some(adapter) = adapter {
                    adapter.disconnect();
                }
                // Stops a kernel the debugger launched.
                drop(launched);
                Ok(Value::Null)
            }
            other => self
                .rule_request(req)
                .or_else(|| self.history_request(req))
                .or_else(|| self.step_back_request(req))
                .or_else(|| self.memory_request(req))
                .or_else(|| self.checkpoint_request(req))
                .or_else(|| self.datamap_request(req))
                .unwrap_or_else(|| Err(format!("unsupported request: {other}"))),
        }
    }

    /// Attaches to `adapter`: listens to it and makes a thread per agent.
    fn install(
        &self,
        adapter: Arc<dyn KernelAdapter>,
        launched: Option<LaunchedKernel>,
    ) -> Result<Value, AdapterError> {
        let weak = Arc::downgrade(&self.shared);
        adapter.set_listener(Arc::new(move |event| {
            if let Some(shared) = weak.upgrade() {
                Shared::on_kernel_event(&shared, event);
            }
        }));
        let agents = adapter.agents()?;
        let info = adapter.kernel_info();
        let old = {
            let mut state = self.shared.state.lock().unwrap();
            if state.fast {
                adapter.set_fast(true)?;
            }
            let old = state.adapter.replace(adapter);
            state.launched = launched;
            state.started = None;
            state.commands = None;
            state.threads.clear();
            for agent in &agents {
                state.thread_by_name(agent);
            }
            old
        };
        if let Some(old) = old {
            old.disconnect();
        }
        for agent in &agents {
            self.shared.start_recording(agent);
        }
        if info.supports_step_back {
            self.shared.send_event(
                "capabilities",
                json!({ "capabilities": { "supportsStepBack": true } }),
            );
        }
        let state = self.shared.state.lock().unwrap();
        let threads: Vec<Value> = state
            .threads
            .iter()
            .map(|t| json!({ "id": t.id, "name": t.name }))
            .collect();
        Ok(json!({ "soar": { "kernel": info.name, "threads": threads } }))
    }

    /// Runs a command; with `record`, adds it and its output to the trace.
    fn run_command(
        &self,
        agent: &str,
        command: &str,
        record: bool,
    ) -> Result<CommandOutput, AdapterError> {
        let adapter = self
            .adapter()
            .map_err(|e| AdapterError::Disconnected(e.to_string()))?;
        let command_index = if record {
            let mut state = self.shared.state.lock().unwrap();
            let thread = state.thread_by_name(agent);
            thread.dirty = true;
            Some(
                thread
                    .trace
                    .push(TraceItem::new(TraceKind::Command, command)),
            )
        } else {
            None
        };
        let first = command.split_whitespace().next().unwrap_or("");
        let is_run = matches!(first, "run" | "step" | "d" | "e");
        let touches_trace = history::changes_trace_settings(command) || first == "source";
        let (recording, wm_dirty, user_trace) = {
            let mut state = self.shared.state.lock().unwrap();
            let recording = state.recording();
            let thread = state.thread_by_name(agent);
            (recording, thread.wm_dirty, thread.user_trace)
        };
        if is_run {
            self.shared.probe_tokens();
        }
        if is_run && recording && wm_dirty {
            // Working memory may have changed since the last keyframe.
            let _ = self.shared.refresh_state(agent);
        }
        if touches_trace && let Some(user) = user_trace {
            // Back to the user's own settings, so the command changes those.
            let _ = adapter.execute(agent, &user.command());
        }
        self.journal(agent, command, &*adapter);
        let result = adapter.execute(agent, command);
        // Read the user's settings now, before loading a datamap (below)
        // makes the kernel trace more than the user asked for.
        if touches_trace {
            let _ = self.shared.read_trace_settings(agent);
        }
        if first == "source" && result.as_ref().is_ok_and(|out| !out.is_error) {
            self.note_sourced(agent, command);
        }
        if let Ok(out) = &result
            && !rule_requests::refused(out)
            && let Some(rule) = crate::rules::rule_name_of(command)
        {
            let mut state = self.shared.state.lock().unwrap();
            let entered = &mut state.thread_by_name(agent).entered;
            entered.insert(rule, command.trim().to_owned());
        }
        if !is_run {
            self.note_changes(agent, command);
        }
        if is_run && let Ok(out) = &result {
            let text = out.text.trim();
            if !text.is_empty() {
                self.shared
                    .state
                    .lock()
                    .unwrap()
                    .thread_by_name(agent)
                    .last_run = Some((text.to_owned(), out.is_error));
            }
        }
        if record {
            let item = match &result {
                Ok(out) => {
                    let text = out
                        .text
                        .trim_end_matches(['\n', '\r'])
                        .trim_start_matches('\n');
                    (!text.is_empty()).then(|| {
                        let kind = if out.is_error {
                            TraceKind::Error
                        } else {
                            TraceKind::Output
                        };
                        TraceItem::new(kind, text)
                    })
                }
                Err(e) => Some(TraceItem::new(TraceKind::Error, e.to_string())),
            };
            if let Some(item) = item {
                let mut state = self.shared.state.lock().unwrap();
                let thread = state.thread_by_name(agent);
                // Output right after its command stays under it; output that
                // follows trace (the summary of a run) stands on its own.
                if command_index.is_some_and(|i| i + 1 == thread.trace.len()) {
                    thread.trace.push(item);
                } else {
                    thread.trace.push_top(item);
                }
                thread.dirty = true;
            }
        }
        result
    }

    /// Remembers a file an agent has sourced: its rules now are as the file
    /// has them, and its Visual Soar project may have a datamap.
    fn note_sourced(&self, agent: &str, command: &str) {
        let Some(file) = sourced_file(command) else {
            return;
        };
        let first_project = {
            let mut state = self.shared.state.lock().unwrap();
            state.sourced.retain(|f| *f != file);
            state.sourced.push(file.clone());
            state.datamap.is_none()
        };
        let sourced = crate::rules::rules_in_sources(std::slice::from_ref(&file));
        self.shared
            .state
            .lock()
            .unwrap()
            .thread_by_name(agent)
            .entered
            .retain(|rule, _| !sourced.contains_key(rule));
        if first_project {
            // The datamap of the Visual Soar project the file is in.
            self.auto_load_datamap(&file);
        }
    }

    /// Starts afresh after a command that reset the agent (`init-soar`), and
    /// marks working memory to be read again after any other that may have
    /// changed it.
    fn note_changes(&self, agent: &str, command: &str) {
        if history::resets_agent(command) {
            let refresh = {
                let mut state = self.shared.state.lock().unwrap();
                let dir = state.history_dir();
                state.breakpoints.reset();
                let thread = state.thread_by_name(agent);
                thread.history = History::new(&dir, agent);
                thread.snapshot = None;
                thread.previous = None;
                thread.rl_series.clear();
                thread.perf_series.clear();
                thread.token_series.clear();
                thread.last_run = None;
                if let Some(check) = thread.datamap.as_mut() {
                    check.needs_seed = true;
                }
                state.recording() || state.datamap.is_some()
            };
            if refresh {
                let _ = self.shared.refresh_state(agent);
            }
        } else if !history::is_read_only(command) {
            self.shared
                .state
                .lock()
                .unwrap()
                .thread_by_name(agent)
                .wm_dirty = true;
        }
    }

    /// Answers at once and runs the kernel on another thread.
    fn start_run(&self, req: &Request, run: RunRequest, reason: &'static str) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        self.adapter()?;
        self.shared.state.lock().unwrap().stop_reason = reason;
        let session = self.clone();
        std::thread::Builder::new()
            .name("run".into())
            .spawn(move || {
                if let Err(e) = session.run_command(&agent, &run.command_line(), true) {
                    session.shared.send_event(
                        "output",
                        json!({ "category": "stderr", "output": format!("{e}\n") }),
                    );
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Value::Null)
    }

    fn completions(&self, req: &Request) -> Outcome {
        let args = &req.arguments;
        let text = args.get("text").and_then(Value::as_str).unwrap_or("");
        // DAP columns start at 1 by default and count UTF-16 code units; the
        // prompt is ASCII in practice, so count characters.
        let column = args
            .get("column")
            .and_then(Value::as_u64)
            .map_or(text.chars().count(), |c| c.saturating_sub(1) as usize);
        let before: String = text.chars().take(column).collect();
        let word_start = before
            .rfind(|c: char| c.is_whitespace() || c == '(' || c == '{')
            .map_or(0, |i| i + 1);
        let word = &before[word_start..];
        let first = before.split_whitespace().next().unwrap_or("");
        let is_first_word = !before[..word_start].chars().any(|c| !c.is_whitespace());

        let mut targets: Vec<(String, &str)> = Vec::new();
        if is_first_word {
            for c in self.command_names() {
                if c.starts_with(word) {
                    targets.push((c, "keyword"));
                }
            }
        } else if !word.starts_with('-') {
            if RULE_COMMANDS.contains(&first)
                && let Ok((_, agent)) = self.agent_arg(req)
                && let Ok(adapter) = self.adapter()
                && let Ok(out) = adapter.execute(&agent, "print --all --name")
            {
                for rule in out.text.split_whitespace() {
                    if rule.starts_with(word) {
                        targets.push((rule.to_owned(), "function"));
                    }
                }
            }
            if word.is_empty() || word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                let (id, _) = self.agent_arg(req)?;
                let mut state = self.shared.state.lock().unwrap();
                if let Some(thread) = state.thread(id) {
                    for ident in thread.trace.recent_identifiers(5_000) {
                        if ident.starts_with(word) && is_identifier(&ident) {
                            targets.push((ident, "variable"));
                        }
                    }
                }
            }
        }
        targets.sort_by(|a, b| a.0.cmp(&b.0));
        targets.dedup_by(|a, b| a.0 == b.0);
        targets.truncate(500);
        let start = before[..word_start].chars().count();
        let length = word.chars().count();
        let targets: Vec<Value> = targets
            .into_iter()
            .map(|(label, kind)| {
                json!({ "label": label, "type": kind, "start": start, "length": length })
            })
            .collect();
        Ok(json!({ "targets": targets }))
    }

    /// Command names and aliases, read from the kernel once per attach.
    fn command_names(&self) -> Vec<String> {
        if let Some(c) = &self.shared.state.lock().unwrap().commands {
            return c.clone();
        }
        let mut names: Vec<String> = DEFAULT_COMMANDS.iter().map(|s| (*s).to_owned()).collect();
        let agent = {
            let state = self.shared.state.lock().unwrap();
            state.threads.first().map(|t| t.name.clone())
        };
        if let (Ok(adapter), Some(agent)) = (self.adapter(), agent) {
            if let Ok(out) = adapter.execute(&agent, "help") {
                names.extend(parse_help(&out.text));
            }
            if let Ok(out) = adapter.execute(&agent, "alias") {
                names.extend(parse_aliases(&out.text));
            }
            names.sort();
            names.dedup();
            self.shared.state.lock().unwrap().commands = Some(names.clone());
        }
        names
    }
}

impl Shared {
    fn take_seq(&self) -> i64 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    fn response(
        &self,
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

    fn event(&self, event: &str, body: Value) -> Message {
        Message::Event(Event {
            seq: self.take_seq(),
            event: event.to_owned(),
            body,
        })
    }

    fn send_event(&self, event: &str, body: Value) {
        (self.sink)(self.event(event, body));
    }

    /// Adds kernel trace to the history and, as far as the user's trace
    /// settings show it, to the visible trace; tests breakpoints, and stops
    /// the kernel when one is hit.
    fn push_trace(self: &Arc<Self>, agent: &str, items: Vec<TraceItem>) {
        let mut state = self.state.lock().unwrap();
        let state = &mut *state;
        state.thread_by_name(agent);
        let Some(thread) = state.threads.iter_mut().find(|t| t.name == agent) else {
            return;
        };
        let mut new_hits = Vec::new();
        let datamap = state
            .datamap
            .as_ref()
            .filter(|_| !state.fast)
            .map(|(d, _)| d.clone());
        for item in items {
            let observed = thread.history.observe(&item, thread.trace.len());
            if let (Some(dm), Some(check)) = (&datamap, thread.datamap.as_mut()) {
                check.observe(dm, &item, thread.history.current());
            }
            if state.breakpoints.any_enabled() && !observed.is_empty() {
                let hits = state.breakpoints.check(thread.history.current(), &observed);
                for hit in &hits {
                    thread.history.mark_hit(hit.id);
                }
                new_hits.extend(hits);
            }
            if thread.user_trace.is_none_or(|u| u.shows(item.kind())) {
                thread.trace.push(item);
            }
        }
        thread.dirty = true;
        if new_hits.is_empty() {
            return;
        }
        state.hits.extend(new_hits);
        if state.stopping {
            return;
        }
        state.stopping = true;
        state.stop_reason = "breakpoint";
        let Some(adapter) = state.adapter.clone() else {
            return;
        };
        if adapter.request_stop(agent) {
            return;
        }
        // The adapter's thread must not wait on the kernel. The stop is for
        // this run only: by the time the thread runs, this run may have
        // ended and the next begun.
        let agent = agent.to_owned();
        let run = state.run_gen;
        let shared = Arc::downgrade(self);
        std::thread::spawn(move || {
            let current = shared.upgrade().is_some_and(|s| {
                let st = s.state.lock().unwrap();
                st.running && st.run_gen == run
            });
            if current {
                let _ = adapter.stop(&agent);
            }
        });
    }

    fn flush_trace_events(&self) {
        let changed: Vec<(i64, u64)> = {
            let mut state = self.state.lock().unwrap();
            state
                .threads
                .iter_mut()
                .filter(|t| t.dirty)
                .map(|t| {
                    t.dirty = false;
                    (t.id, t.trace.len())
                })
                .collect()
        };
        for (id, length) in changed {
            self.send_event(
                "soar/traceChanged",
                json!({ "threadId": id, "length": length }),
            );
        }
    }

    fn on_kernel_event(shared: &Arc<Shared>, event: KernelEvent) {
        let replaying = shared.state.lock().unwrap().replaying;
        match event {
            KernelEvent::Trace { .. } | KernelEvent::RunStarted | KernelEvent::RunStopped
                if replaying => {}
            KernelEvent::Trace { agent, items } => shared.push_trace(&agent, items),
            KernelEvent::RunStarted => {
                let first = {
                    let mut state = shared.state.lock().unwrap();
                    state.running = true;
                    state.run_gen += 1;
                    state.stopping = false;
                    state.hits.clear();
                    state.threads.first().map_or(1, |t| t.id)
                };
                shared.send_event(
                    "continued",
                    json!({ "threadId": first, "allThreadsContinued": true }),
                );
            }
            KernelEvent::RunStopped => {
                // Asking for decision counts waits on the kernel, which the
                // adapter's thread must not do.
                let shared = shared.clone();
                std::thread::spawn(move || shared.report_stop());
            }
            KernelEvent::AgentCreated(name) => {
                let id = shared.state.lock().unwrap().thread_by_name(&name).id;
                let s = shared.clone();
                let agent = name.clone();
                std::thread::spawn(move || s.start_recording(&agent));
                shared.send_event("thread", json!({ "reason": "started", "threadId": id }));
            }
            KernelEvent::AgentDestroyed(name) => {
                let id = {
                    let mut state = shared.state.lock().unwrap();
                    let id = state.threads.iter().find(|t| t.name == name).map(|t| t.id);
                    state.threads.retain(|t| t.name != name);
                    id
                };
                if let Some(id) = id {
                    shared.send_event("thread", json!({ "reason": "exited", "threadId": id }));
                }
            }
            KernelEvent::CommandFromOther { agent, command } => {
                // This asks the kernel things, which the adapter's thread
                // must not do.
                let session = Session {
                    shared: shared.clone(),
                };
                std::thread::spawn(move || session.command_from_other(&agent, &command));
            }
            KernelEvent::Disconnected(reason) => {
                let (adapter, launched) = {
                    let mut state = shared.state.lock().unwrap();
                    state.running = false;
                    (state.adapter.take(), state.launched.take())
                };
                drop(launched);
                if adapter.is_some() {
                    shared.send_event(
                        "output",
                        json!({ "category": "console", "output": format!("Kernel disconnected: {reason}\n") }),
                    );
                    shared.send_event("terminated", Value::Null);
                }
                drop(adapter);
            }
            KernelEvent::Warning(text) => {
                shared.send_event(
                    "output",
                    json!({ "category": "stderr", "output": format!("{text}\n") }),
                );
            }
        }
    }

    /// Reads an agent's goal stack and working memory. The snapshot it
    /// replaces becomes the one changes are measured from, unless it was
    /// taken at the same decision.
    fn refresh_state(&self, agent: &str) -> Result<(), AdapterError> {
        let adapter = self
            .state
            .lock()
            .unwrap()
            .adapter
            .clone()
            .ok_or_else(|| AdapterError::Disconnected("not attached".to_owned()))?;
        let stack_out = adapter.execute(agent, state::STACK_COMMAND)?;
        let mut stack = parse_stack(&stack_out.text);
        let bottom = stack.last().map_or("S1".to_owned(), |s| s.id.clone());
        let wm_out = adapter.execute(agent, &state::wm_command(&bottom))?;
        if wm_out.is_error {
            return Err(AdapterError::Command(wm_out.text));
        }
        let decision = adapter.decision_count(agent)?;
        let mut state = self.state.lock().unwrap();
        let recording = state.recording();
        let datamap = state.datamap.as_ref().map(|(d, _)| d.clone());
        let thread = state.thread_by_name(agent);
        for goal in &mut stack {
            if let Some((index, d)) = thread.trace.state_start(&goal.id) {
                goal.trace_index = Some(index);
                goal.start_decision = Some(d);
            }
        }
        let snapshot = Snapshot {
            decision,
            wmes: parse_wmes(&wm_out.text),
            stack,
        };
        if recording {
            thread.history.keyframe(&snapshot);
            thread.wm_dirty = false;
        }
        thread.snapshot_stale = false;
        if let (Some(dm), Some(check)) = (&datamap, thread.datamap.as_mut())
            && (check.needs_seed || check.decision() > snapshot.decision)
        {
            check.seed(dm, &snapshot.wmes, &snapshot.stack, snapshot.decision);
        }
        if let Some(old) = thread.snapshot.replace(snapshot)
            && old.decision != decision
        {
            thread.previous = Some(old);
        }
        Ok(())
    }

    /// Reads the user's trace settings from the kernel (which must hold
    /// only the user's settings), then adds what recording and breakpoints
    /// need.
    fn read_trace_settings(&self, agent: &str) -> Result<(), AdapterError> {
        let adapter = self
            .state
            .lock()
            .unwrap()
            .adapter
            .clone()
            .ok_or_else(|| AdapterError::Disconnected("not attached".to_owned()))?;
        let out = adapter.execute(agent, "trace")?;
        let user = TraceSettings::parse(&out.text);
        let settings = {
            let mut state = self.state.lock().unwrap();
            state.thread_by_name(agent).user_trace = user;
            user.map(|u| state.kernel_trace(u))
        };
        if let Some(settings) = settings
            && Some(settings) != user
        {
            adapter.execute(agent, &settings.command())?;
        }
        Ok(())
    }

    /// Sets the kernel's trace settings for every agent from the user's,
    /// plus what recording and breakpoints need.
    fn apply_trace_settings(&self) {
        let (adapter, agents, precise) = {
            let state = self.state.lock().unwrap();
            let agents: Vec<(String, TraceSettings)> = state
                .threads
                .iter()
                .filter_map(|t| Some((t.name.clone(), state.kernel_trace(t.user_trace?))))
                .collect();
            let precise = state.breakpoints.any_enabled() && !state.fast;
            (state.adapter.clone(), agents, precise)
        };
        let Some(adapter) = adapter else { return };
        adapter.set_precise_stops(precise);
        for (agent, settings) in agents {
            let _ = adapter.execute(&agent, &settings.command());
        }
    }

    /// Reads an agent's trace settings and, when recording, takes the
    /// history's first keyframe.
    fn start_recording(&self, agent: &str) {
        if let Err(e) = self.read_trace_settings(agent) {
            self.send_event(
                "output",
                json!({ "category": "stderr", "output": format!("Could not read the trace settings: {e}\n") }),
            );
        }
        if self.state.lock().unwrap().recording() {
            let _ = self.refresh_state(agent);
        }
    }

    /// Sends `stopped` with each agent's decision count, after reading
    /// working memory if a client is showing it.
    fn report_stop(&self) {
        let (adapter, agents, reason) = {
            let mut state = self.state.lock().unwrap();
            state.running = false;
            let reason = std::mem::replace(&mut state.stop_reason, "pause");
            let agents: Vec<(i64, String, u64)> = state
                .threads
                .iter()
                .map(|t| (t.id, t.name.clone(), t.trace.current_decision()))
                .collect();
            (
                state.adapter.clone(),
                agents,
                if reason.is_empty() { "pause" } else { reason },
            )
        };
        let mut decisions = serde_json::Map::new();
        let mut phases = serde_json::Map::new();
        for (id, name, from_trace) in &agents {
            let n = adapter
                .as_ref()
                .and_then(|a| a.decision_count(name).ok())
                .unwrap_or(*from_trace);
            decisions.insert(id.to_string(), json!(n));
            if let Some(p) = adapter
                .as_ref()
                .and_then(|a| a.current_phase(name).ok().flatten())
            {
                phases.insert(id.to_string(), json!(p));
            }
        }
        let read_state = {
            let state = self.state.lock().unwrap();
            state.watch_state || state.recording()
        };
        if read_state {
            for (id, name, _) in &agents {
                // Reading working memory is the slow part of a stop. Skip it
                // when another run has already started (an application that
                // runs its agents a decision at a time), and for agents not
                // being shown: they are read when a client asks for them.
                let skip = {
                    let mut state = self.state.lock().unwrap();
                    let skip = state.running || state.shown.is_some_and(|s| s != *id);
                    if skip && let Some(t) = state.thread(*id) {
                        t.snapshot_stale = true;
                        // The next run from the debugger keyframes it first.
                        t.wm_dirty = true;
                    }
                    skip
                };
                if skip {
                    continue;
                }
                if let Err(e) = self.refresh_state(name) {
                    self.send_event(
                        "output",
                        json!({ "category": "stderr", "output": format!("Could not read working memory: {e}\n") }),
                    );
                }
            }
        }
        let names: Vec<String> = agents.iter().map(|a| a.1.clone()).collect();
        let (sample_rl, running_again) = {
            let state = self.state.lock().unwrap();
            (state.rl_watch && !state.fast, state.running)
        };
        // Sampling, too, would only hold up a run that has already started.
        if !running_again {
            if sample_rl {
                self.sample_rl(&names);
            }
            self.sample_perf(&names);
        }
        self.flush_trace_events();
        let first = agents.first().map_or(1, |a| a.0);
        let hits = std::mem::take(&mut self.state.lock().unwrap().hits);
        let mut body = json!({
            "reason": reason,
            "threadId": first,
            "allThreadsStopped": true,
            "soar": { "decisions": decisions, "phases": phases },
        });
        if !hits.is_empty() {
            body["reason"] = json!("breakpoint");
            body["hitBreakpointIds"] = json!(hits.iter().map(|h| h.id).collect::<Vec<_>>());
            body["description"] = json!(hits[0].description);
            body["soar"]["hits"] = json!(hits);
        }
        self.send_event("stopped", body);
    }
}

fn notify_loop(shared: &Weak<Shared>) {
    loop {
        std::thread::sleep(TRACE_NOTIFY_INTERVAL);
        let Some(shared) = shared.upgrade() else {
            return;
        };
        shared.flush_trace_events();
    }
}

fn row_json(record: &TraceRecord, row: &ViewRow) -> Value {
    let mut v = serde_json::to_value(record).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut v {
        map.insert("level".into(), json!(row.level));
        if row.hidden > 0 {
            map.insert("hidden".into(), json!(row.hidden));
        }
        if record.kind.is_header() && record.end(u64::MAX) != record.index + 1 {
            map.insert("foldable".into(), json!(true));
        }
    }
    v
}

fn view_arg(args: &Value) -> Result<ViewSpec, String> {
    match args.get("view") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("bad view: {e}")),
        None => Ok(ViewSpec::default()),
    }
}

fn port_arg(args: &Value) -> Result<Option<u16>, String> {
    match args.get("port") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .map(Some)
            .ok_or_else(|| format!("bad port: {v}")),
    }
}

/// Quotes a file name for a Soar command if it has spaces.
/// The file a `source` command names, if it is there, from the debugger's
/// folder (the folder an embedded kernel sources from).
fn sourced_file(command: &str) -> Option<PathBuf> {
    let rest = command.trim().strip_prefix("source")?;
    let path = PathBuf::from(crate::rules::path_argument(rest)?);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    path.is_file().then_some(path)
}

fn quote(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("{{{path}}}")
    } else {
        path.to_owned()
    }
}

/// Command names from the output of `help`: the one-word lines.
fn parse_help(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .map(str::to_owned)
        .collect()
}

/// Alias names from the output of `alias`: lines of the form `name = expansion`.
fn parse_aliases(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let (name, _) = l.split_once(" = ")?;
            let name = name.trim();
            (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| name.to_owned())
        })
        .collect()
}

fn default_export_path(agent: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_owned());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = format!("soar-trace-{agent}-{stamp}.txt");
    std::path::Path::new(&home)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn open_with_system(path: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Harness {
        session: Session,
        events: Arc<Mutex<Vec<Message>>>,
        seq: i64,
    }

    impl Harness {
        fn new() -> Self {
            Self::with_kernel(Arc::new(FakeKernel::new()))
        }

        fn with_kernel(kernel: Arc<FakeKernel>) -> Self {
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink_events = events.clone();
            let session = Session::with_adapter(
                kernel,
                Arc::new(move |m| sink_events.lock().unwrap().push(m)),
            )
            .unwrap();
            Self {
                session,
                events,
                seq: 0,
            }
        }

        /// A session with no kernel yet.
        #[cfg(feature = "soar-rust")]
        fn empty() -> Self {
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink_events = events.clone();
            let session = Session::new(Arc::new(move |m| sink_events.lock().unwrap().push(m)));
            Self {
                session,
                events,
                seq: 0,
            }
        }

        fn request(&mut self, command: &str, arguments: Value) -> Vec<Message> {
            self.seq += 1;
            self.session.handle(Message::Request(Request {
                seq: self.seq,
                command: command.to_owned(),
                arguments,
            }))
        }

        fn ok(&mut self, command: &str, arguments: Value) -> Value {
            let out = self.request(command, arguments);
            let r = response(&out[0]);
            assert!(r.success, "{command} failed: {:?}", r.message);
            r.body.clone()
        }

        /// Waits for an event from the sink.
        fn wait_event(&self, name: &str) -> Value {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                {
                    let mut events = self.events.lock().unwrap();
                    if let Some(i) = events
                        .iter()
                        .position(|m| matches!(m, Message::Event(e) if e.event == name))
                    {
                        if let Message::Event(e) = events.remove(i) {
                            return e.body;
                        }
                    }
                }
                assert!(Instant::now() < deadline, "no {name} event");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn response(msg: &Message) -> &Response {
        match msg {
            Message::Response(r) => r,
            other => panic!("expected a response, got {other:?}"),
        }
    }

    #[test]
    fn initialize_reports_versions_and_sends_initialized() {
        let mut h = Harness::new();
        let out = h.request("initialize", json!({"adapterID": "soar"}));
        let r = response(&out[0]);
        assert!(r.success);
        assert_eq!(r.body["soar"]["coreVersion"], VERSION);
        assert_eq!(r.body["soar"]["kernel"], "Fake kernel");
        assert_eq!(r.body["supportsCompletionsRequest"], true);
        assert!(matches!(&out[1], Message::Event(e) if e.event == "initialized"));
    }

    #[test]
    fn requests_fail_cleanly_without_a_kernel() {
        let session = Session::new(Arc::new(|_| {}));
        let out = session.handle(Message::Request(Request {
            seq: 1,
            command: "evaluate".into(),
            arguments: json!({"expression": "print s1"}),
        }));
        assert!(!response(&out[0]).success);
    }

    #[test]
    fn attach_to_the_fake_kernel() {
        let session = Session::new(Arc::new(|_| {}));
        let out = session.handle(Message::Request(Request {
            seq: 1,
            command: "attach".into(),
            arguments: json!({"kernel": "fake"}),
        }));
        let r = response(&out[0]);
        assert!(r.success);
        assert_eq!(r.body["soar"]["threads"][0]["name"], "soar1");
    }

    #[test]
    fn trace_window_reports_the_users_watch_settings() {
        let mut h = Harness::new();
        let t = h.ok("soar/trace", json!({"threadId": 1}));
        assert_eq!(t["userTrace"]["decisions"], true);
        assert_eq!(t["userTrace"]["phases"], false);
        h.ok(
            "evaluate",
            json!({"expression": "watch 3", "context": "repl"}),
        );
        let t = h.ok("soar/trace", json!({"threadId": 1}));
        assert_eq!(t["userTrace"]["phases"], true);
        assert_eq!(t["userTrace"]["userRules"], true);
        assert_eq!(t["userTrace"]["wmes"], false);
        h.ok(
            "evaluate",
            json!({"expression": "trace -p remove", "context": "repl"}),
        );
        let t = h.ok("soar/trace", json!({"threadId": 1}));
        assert_eq!(t["userTrace"]["phases"], false);
        assert_eq!(t["userTrace"]["decisions"], true);
    }

    #[test]
    fn loading_a_datamap_keeps_the_users_watch_level() {
        let rules = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/agents/datamap/counter/rules.soar"
        );
        for launch_source in [true, false] {
            let mut h = Harness::empty();
            if launch_source {
                h.ok("launch", json!({"kernel": "soar-rust", "source": rules}));
            } else {
                h.ok("launch", json!({"kernel": "soar-rust"}));
                h.ok(
                    "evaluate",
                    json!({"expression": format!("source {{{rules}}}"), "context": "repl"}),
                );
            }
            assert_eq!(h.ok("soar/datamap", json!({}))["loaded"], true);
            // The kernel traces preferences for the datamap, but the
            // user's own level stays Soar's default, watch 1.
            let t = h.ok("soar/trace", json!({}));
            let user = &t["userTrace"];
            assert_eq!(user["decisions"], true, "{t}");
            assert_eq!(user["phases"], false, "{t}");
            assert_eq!(user["wmes"], false, "{t}");
            assert_eq!(user["preferences"], false, "{t}");
        }
    }

    #[test]
    fn reads_working_memory_at_a_stop_only_for_the_agent_shown() {
        let kernel = Arc::new(FakeKernel::new());
        let mut h = Harness::with_kernel(kernel.clone());
        h.ok("soar/createAgent", json!({"name": "soar2"}));
        // The client shows soar1.
        h.ok("soar/state", json!({"threadId": 1}));
        let reads = |agent: &str| {
            kernel
                .commands()
                .iter()
                .filter(|(a, c)| a == agent && c.starts_with("print --internal"))
                .count()
        };
        // A new agent's first read happens on its own thread.
        let start = std::time::Instant::now();
        while reads("soar2") == 0 && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (one, two) = (reads("soar1"), reads("soar2"));
        h.ok("soar/run", json!({"unit": "decision", "count": 2}));
        h.wait_event("stopped");
        assert_eq!(reads("soar1"), one + 1, "the shown agent is read");
        assert_eq!(reads("soar2"), two, "the other agent is not");
        // Showing soar2 reads it then, and it is up to date.
        let s = h.ok("soar/state", json!({"threadId": 2}));
        assert_eq!(reads("soar2"), two + 1);
        assert_eq!(s["decision"], 2, "{s}");
    }

    #[test]
    fn evaluate_runs_a_command_and_records_it() {
        let mut h = Harness::new();
        let body = h.ok("evaluate", json!({"expression": "print s1"}));
        assert_eq!(body["result"], "fake: print s1");
        let trace = h.ok("soar/trace", json!({"threadId": 1}));
        assert_eq!(trace["total"], 2);
        assert_eq!(trace["rows"][0]["kind"], "command");
        assert_eq!(trace["rows"][1]["kind"], "output");
        assert_eq!(trace["rows"][1]["level"], 1);

        // Hover evaluations are not recorded.
        h.ok(
            "evaluate",
            json!({"expression": "print s1", "context": "hover"}),
        );
        assert_eq!(h.ok("soar/trace", json!({}))["total"], 2);
    }

    #[test]
    fn command_errors_are_marked() {
        let mut h = Harness::new();
        let body = h.ok("evaluate", json!({"expression": "source missing.soar"}));
        assert_eq!(body["soar"]["isError"], true);
        let trace = h.ok("soar/trace", json!({}));
        assert_eq!(trace["rows"][1]["kind"], "error");
        assert_eq!(trace["rows"][1]["parent"], 0);
    }

    #[test]
    fn next_steps_one_decision_and_stops() {
        let mut h = Harness::new();
        h.ok("next", json!({"threadId": 1}));
        h.wait_event("continued");
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["reason"], "step");
        assert_eq!(stopped["soar"]["decisions"]["1"], 1);
        let trace = h.ok("soar/trace", json!({"threadId": 1}));
        let kinds: Vec<&str> = trace["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, vec!["command", "decision", "output"]);
        assert_eq!(trace["rows"][1]["text"], "O: O1 (wait)");
    }

    #[test]
    fn run_n_and_trace_events() {
        let mut h = Harness::new();
        h.ok("evaluate", json!({"expression": "watch 3"}));
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["soar"]["decisions"]["1"], 3);
        assert_eq!(stopped["soar"]["phases"]["1"], "apply");
        let changed = h.wait_event("soar/traceChanged");
        assert_eq!(changed["threadId"], 1);

        // Folding decisions leaves the command and the three decisions;
        // filtering to decisions leaves just the three.
        let view = json!({"fold": {"decisions": true}});
        let t = h.ok("soar/trace", json!({"view": view}));
        // watch 3, the run command, the first propose phase
        // and its firing, three decisions, the run's summary.
        assert_eq!(t["total"], 8);
        let view = json!({"kinds": ["decision"]});
        let t = h.ok("soar/trace", json!({"view": view, "start": 0, "count": 10}));
        assert_eq!(t["total"], 3);
        assert_eq!(t["rows"][2]["decision"], 3);

        let found = h.ok(
            "soar/traceSearch",
            json!({"query": "fake*propose", "by": "rule"}),
        );
        assert_eq!(found["total"], 3);
        assert!(found["row"].is_u64());

        // A hit inside a folded decision says which header to unfold.
        let found = h.ok(
            "soar/traceSearch",
            json!({"query": "fake*propose", "by": "rule", "from": found["index"], "view": {"fold": {"decisions": true}}}),
        );
        assert_eq!(found["ordinal"], 2);
        assert_eq!(found["unfold"].as_array().unwrap().len(), 1);
        assert!(found["row"].is_u64());
        let index = found["index"].as_u64().unwrap();
        let located = h.ok("soar/traceLocate", json!({"index": index}));
        assert!(located["row"].is_u64());
    }

    #[test]
    fn pause_stops_a_run() {
        let mut h = Harness::new();
        h.ok("continue", json!({"threadId": 1}));
        h.wait_event("continued");
        std::thread::sleep(Duration::from_millis(30));
        h.ok("pause", json!({"threadId": 1}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["reason"], "pause");
        let n = stopped["soar"]["decisions"]["1"].as_u64().unwrap();
        assert!(n > 0 && n < FakeKernel::FOREVER_LIMIT);
    }

    #[test]
    fn several_agents_are_threads() {
        let mut h = Harness::new();
        let body = h.ok("soar/createAgent", json!({"name": "soar2"}));
        assert_eq!(body["threadId"], 2);
        let threads = h.ok("threads", Value::Null);
        assert_eq!(threads["threads"][1]["name"], "soar2");
        h.ok("evaluate", json!({"expression": "print s1", "threadId": 2}));
        assert_eq!(h.ok("soar/trace", json!({"threadId": 2}))["total"], 2);
        assert_eq!(h.ok("soar/trace", json!({"threadId": 1}))["total"], 0);
    }

    #[test]
    fn state_marks_changes_between_stops() {
        let mut h = Harness::new();
        let s = h.ok("soar/state", json!({}));
        assert_eq!(s["decision"], 0);
        assert_eq!(s["stack"][0]["id"], "S1");
        assert!(s.get("since").is_none());
        h.ok("soar/run", json!({"unit": "decision", "count": 2}));
        h.wait_event("stopped");
        let s = h.ok("soar/state", json!({}));
        assert_eq!(s["decision"], 2);
        assert_eq!(s["since"], 0);
        assert_eq!(s["stack"][0]["operator"]["name"], "wait");
        // The operator, its acceptable preference and its name were added.
        assert_eq!(s["added"].as_array().unwrap().len(), 3);
        h.ok("next", json!({}));
        h.wait_event("stopped");
        let s = h.ok("soar/state", json!({}));
        assert_eq!(s["since"], 2);
        assert_eq!(s["removed"].as_array().unwrap().len(), 3);
        assert_eq!(s["removed"][1]["value"], "O2");
        // Refreshing at the same decision keeps the marks.
        let again = h.ok("soar/state", json!({"refresh": true}));
        assert_eq!(again["since"], 2);
    }

    #[test]
    fn preferences_goal_stack_and_variables() {
        let mut h = Harness::new();
        h.ok("next", json!({}));
        h.wait_event("stopped");
        let p = h.ok("soar/preferences", json!({"state": "S1"}));
        assert_eq!(p["candidates"][0]["id"], "O1");
        assert_eq!(
            p["candidates"][0]["preferences"][0]["rule"],
            "fake*propose*wait"
        );
        assert!(!response(&h.request("soar/preferences", json!({"state": "x"}))[0]).success);
        let frames = h.ok("stackTrace", json!({"threadId": 1}));
        let frame = &frames["stackFrames"][0];
        assert_eq!(frame["name"], "S1 · O1 (wait)");
        let scopes = h.ok("scopes", json!({"frameId": frame["id"]}));
        let reference = scopes["scopes"][0]["variablesReference"].clone();
        let vars = h.ok("variables", json!({"variablesReference": reference}));
        let vars = vars["variables"].as_array().unwrap();
        assert_eq!(vars[0]["name"], "^io");
        assert!(vars[0]["variablesReference"].as_i64().unwrap() > 0);
        let op = vars.iter().find(|v| v["value"] == "O1").unwrap();
        assert!(op["variablesReference"].as_i64().unwrap() > 0);
        assert!(vars.iter().any(|v| v["value"] == "O1 +"));
        let support = h.ok("soar/wmeSupport", json!({"id": "S1"}));
        assert_eq!(support["support"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn modules_stats_and_run_summaries() {
        let mut h = Harness::new();
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        h.wait_event("stopped");
        let m = h.ok("soar/modules", json!({}));
        assert_eq!(m["smem"]["available"], true);
        assert_eq!(m["smem"]["enabled"], false);
        assert_eq!(m["epmem"]["available"], false);
        assert_eq!(m["rl"]["available"], false);
        assert_eq!(m["chunking"]["available"], false);

        let s = h.ok("soar/stats", json!({}));
        assert_eq!(s["stats"]["decisions"], 3);
        assert_eq!(s["stats"]["wmCurrent"], 7);
        assert_eq!(s["topRules"][0][0], "fake*propose*wait");

        let dir = std::env::temp_dir().join(format!("soar-summaries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let saved = h.ok(
            "soar/saveRunSummary",
            json!({"label": "v1", "directory": dir}),
        );
        assert_eq!(saved["summary"]["label"], "v1");
        let list = h.ok("soar/runSummaries", json!({"directory": dir}));
        assert_eq!(list["summaries"].as_array().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rules_matches_history_why_not_and_edits() {
        let mut h = Harness::new();
        h.ok("evaluate", json!({"expression": "watch 3"}));
        h.ok("soar/run", json!({"unit": "decision", "count": 2}));
        h.wait_event("stopped");
        let list = h.ok("soar/rules", json!({}));
        let rules = list["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["role"], "propose");
        assert_eq!(rules[0]["firings"], 2);
        assert_eq!(rules[1]["kind"], "user");

        let rule = h.ok("soar/rule", json!({"name": "fake*propose*wait"}));
        assert_eq!(rule["history"].as_array().unwrap().len(), 2);
        // A firing belongs to the decision before it: proposals fire before
        // the decision that selects.
        assert_eq!(rule["history"][1]["decision"], 1);
        assert_eq!(rule["matches"]["complete"], 1);
        assert_eq!(
            rule["matches"]["instantiations"][0]["bindings"]["<s>"],
            "S1"
        );
        let rule = h.ok("soar/rule", json!({"name": "fake*apply*wait"}));
        assert_eq!(rule["matches"]["conditions"][1]["failing"], true);
        assert_eq!(rule["matches"]["matched"], 1);
        assert!(!response(&h.request("soar/rule", json!({}))[0]).success);

        let why = h.ok("soar/whyNot", json!({"pattern": "(S1 ^waited *)"}));
        assert_eq!(why["candidates"][0]["rule"], "fake*apply*wait");
        assert_eq!(why["candidates"][0]["failing"], "(<s> ^operator <o>)");
        assert!(!response(&h.request("soar/whyNot", json!({"pattern": "nonsense"}))[0]).success);

        let path = std::env::temp_dir().join(format!("rule-edit-{}.soar", std::process::id()));
        std::fs::write(
            &path,
            "# top\nsp {fake*apply*wait\n  (state <s>)\n-->\n  (<s> ^a b)\n}\n",
        )
        .unwrap();
        let file = path.to_string_lossy().into_owned();
        let text = "sp {fake*apply*wait\n  (state <s>)\n-->\n  (<s> ^waited yes)\n}";
        let edit = h.ok(
            "soar/ruleEdit",
            json!({"text": text, "writeToFile": true, "file": file}),
        );
        assert_eq!(edit["written"], file.as_str());
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after, format!("# top\n{text}\n"));
        // The file is remembered for the rule from now on.
        let rule = h.ok("soar/rule", json!({"name": "fake*apply*wait"}));
        assert_eq!(rule["file"], file.as_str());
        assert_eq!(rule["line"], 2);
        assert_eq!(rule["source"], text);
        std::fs::remove_file(&path).unwrap();
        let brk = h.ok(
            "soar/ruleBreak",
            json!({"name": "fake*apply*wait", "enable": true}),
        );
        assert_eq!(brk["breakpoint"], true);
    }

    /// Sourcing a file of a Visual Soar project loads its datamap; WMEs
    /// that do not fit it are flagged with the rule that made them, and
    /// coverage lists what was never created. Nothing is checked in Fast
    /// Execution.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn datamap_checks_working_memory_on_embedded_kernels() {
        {
            let kernel = "soar-rust";
            let rules = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/agents/datamap/counter/rules.soar"
            );
            let mut h = Harness::empty();
            h.ok("launch", json!({"kernel": kernel, "source": rules}));
            let report = h.ok("soar/datamap", json!({}));
            assert_eq!(report["loaded"], true, "{report}");
            assert_eq!(report["rules"], 5, "{report}");
            h.ok("soar/run", json!({"unit": "decision", "count": 8}));
            h.wait_event("stopped");
            let report = h.ok("soar/datamap", json!({"coverage": true}));
            let issues = report["issues"].as_array().unwrap();
            let colour = issues
                .iter()
                .find(|i| i["attr"] == "colour")
                .unwrap_or_else(|| panic!("{report}"));
            assert_eq!(colour["kind"], "attribute");
            assert_eq!(colour["path"], "top state");
            assert_eq!(colour["rules"], json!(["count*colour"]), "{colour}");
            let count = issues
                .iter()
                .find(|i| i["attr"] == "count")
                .expect("count flagged");
            assert_eq!(count["kind"], "value");
            assert_eq!(count["rules"], json!(["count*up"]), "{count}");
            let never: Vec<&str> = report["coverage"]["neverCreated"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["path"].as_str().unwrap())
                .collect();
            assert_eq!(never, vec!["top state ^unused"], "{report}");

            // Fast Execution: nothing more is checked.
            h.ok("soar/clearDatamapFindings", json!({}));
            h.ok("soar/setFast", json!({"fast": true}));
            h.ok("soar/run", json!({"unit": "decision", "count": 4}));
            h.wait_event("stopped");
            let report = h.ok("soar/datamap", json!({}));
            assert_eq!(report["fast"], true);
            assert_eq!(report["issues"], json!([]), "{report}");
        }
    }

    /// Soar-Rust counts each decision's rete tokens in its per-cycle table:
    /// the debugger turns tracking on before the first run and graphs every
    /// decision, reading only what is new at each stop. Going back drops the
    /// decisions that are run again.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn embedded_kernels_give_tokens_per_decision() {
        let kernel = "soar-rust";
        let rules = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/agents/water-jug-lookahead.soar"
        );
        let mut h = Harness::empty();
        h.ok("launch", json!({"kernel": kernel, "source": rules}));
        h.ok("soar/run", json!({"unit": "decision", "count": 5}));
        h.wait_event("stopped");
        let stats = h.ok("soar/stats", json!({}));
        let tokens = stats["tokens"]
            .as_array()
            .unwrap_or_else(|| panic!("{stats}"));
        let decisions: Vec<u64> = tokens.iter().map(|p| p[0].as_u64().unwrap()).collect();
        // A run by decisions stops before the last one's apply phase; its
        // row comes at the end of its cycle, with the next stop.
        assert_eq!(decisions, [1, 2, 3, 4], "{kernel}: {stats}");
        assert!(tokens.iter().all(|p| p[1].as_u64().unwrap() > 0), "{stats}");
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        h.wait_event("stopped");
        let stats = h.ok("soar/stats", json!({}));
        let decisions: Vec<u64> = stats["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_u64().unwrap())
            .collect();
        assert_eq!(decisions, (1..=7).collect::<Vec<_>>(), "{stats}");
        // The kernel's own table holds only what came since the last stop.
        let table = h.ok(
            "evaluate",
            json!({"expression": "stats --cycle-csv", "context": "repl"}),
        );
        assert_eq!(
            table["result"].as_str().unwrap().trim().lines().count(),
            1,
            "{table}"
        );
    }

    /// Fast Execution pauses token tracking, so the kernel keeps no rows
    /// during long fast runs; turning it off resumes the counts, with a gap.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn fast_execution_pauses_token_tracking() {
        let rules = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/counter.soar");
        let run = |h: &mut Harness, n: u64| {
            h.ok("soar/run", json!({"unit": "decision", "count": n}));
            h.wait_event("stopped");
        };
        let decisions = |h: &mut Harness| -> Vec<u64> {
            h.ok("soar/stats", json!({}))["tokens"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p[0].as_u64().unwrap())
                .collect()
        };
        // Nothing at all, not even a header, when the kernel is not tracking.
        let table = |h: &mut Harness| {
            h.ok(
                "evaluate",
                json!({"expression": "stats --cycle-csv", "context": "watch"}),
            )["result"]
                .as_str()
                .unwrap()
                .trim()
                .to_owned()
        };
        let mut h = Harness::empty();
        h.ok("launch", json!({"kernel": "soar-rust", "source": rules}));
        run(&mut h, 5);
        assert_ne!(table(&mut h), "");
        h.ok("soar/setFast", json!({"fast": true}));
        assert_eq!(table(&mut h), "");
        run(&mut h, 20);
        run(&mut h, 5);
        assert_eq!(table(&mut h), "");
        assert_eq!(decisions(&mut h), [1, 2, 3, 4]);
        h.ok("soar/setFast", json!({"fast": false}));
        run(&mut h, 3);
        // The decision under way when tracking resumed is counted.
        assert_eq!(decisions(&mut h), [1, 2, 3, 4, 30, 31, 32]);
        let stats = h.ok("soar/stats", json!({}));
        assert_eq!(stats["tokenGaps"], json!([[5, 29]]), "{stats}");

        // Tracking the user turned off stays off.
        h.ok(
            "evaluate",
            json!({"expression": "stats --stop-track", "context": "repl"}),
        );
        run(&mut h, 1);
        h.ok("soar/setFast", json!({"fast": true}));
        h.ok("soar/setFast", json!({"fast": false}));
        run(&mut h, 1);
        assert_eq!(table(&mut h), "");
    }

    /// An agent whose first run is a fast one is not tracked during it, and
    /// is afterwards.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn tokens_are_counted_after_a_fast_first_run() {
        let rules = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/counter.soar");
        let mut h = Harness::empty();
        h.ok("launch", json!({"kernel": "soar-rust", "source": rules}));
        h.ok("soar/setFast", json!({"fast": true}));
        h.ok("soar/run", json!({"unit": "decision", "count": 10}));
        h.wait_event("stopped");
        let stats = h.ok("soar/stats", json!({}));
        assert_eq!(stats["tokens"], json!([]), "{stats}");
        assert_eq!(stats["tokenGaps"], json!([]), "{stats}");
        h.ok("soar/setFast", json!({"fast": false}));
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        h.wait_event("stopped");
        let stats = h.ok("soar/stats", json!({}));
        let first: Vec<u64> = stats["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_u64().unwrap())
            .collect();
        assert_eq!(first, [10, 11, 12], "{stats}");
    }

    /// Kernels without a tokens column (CSoar, the fake kernel) give none.
    #[test]
    fn no_tokens_without_a_tokens_column() {
        let mut h = Harness::new();
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        h.wait_event("stopped");
        let stats = h.ok("soar/stats", json!({}));
        assert!(stats.get("tokens").is_none(), "{stats}");
    }

    /// Soar-Rust before 0.1.0 has no `print --filename`; with or without it, the rule
    /// browser still lists and shows rules, with files read from the
    /// sourced files, and no warning.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn embedded_kernels_show_rules_with_files() {
        {
            let kernel = "soar-rust";
            let dir = std::env::temp_dir().join(format!("{kernel}-rules-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            let top = dir.join("top.soar");
            std::fs::write(
                &top,
                "pushd sub\nsource ops.soar\npopd\nsp {top*elaborate*a (state <s> ^superstate nil) --> (<s> ^a 1)}\n",
            )
            .unwrap();
            std::fs::write(
                dir.join("sub").join("ops.soar"),
                "\nsp {sub*propose*b\n   (state <s> ^a 1)\n-->\n   (<s> ^operator <o> +)\n   (<o> ^name b)}\n",
            )
            .unwrap();
            let mut h = Harness::empty();
            h.ok(
                "launch",
                json!({"kernel": kernel, "source": top.to_str().unwrap()}),
            );
            h.ok("soar/run", json!({"unit": "decision", "count": 2}));
            h.wait_event("stopped");
            let list = h.ok("soar/rules", json!({}));
            let rules = list["rules"].as_array().unwrap();
            let find = |n: &str| rules.iter().find(|r| r["name"] == n).cloned();
            let b = find("sub*propose*b").unwrap_or_else(|| panic!("{kernel}: {list}"));
            assert!(
                b["file"].as_str().unwrap().ends_with("ops.soar"),
                "{kernel}: {b}"
            );
            assert_eq!(b["line"], 2, "{kernel}: {b}");
            assert!(
                find("top*elaborate*a").unwrap()["file"]
                    .as_str()
                    .unwrap()
                    .ends_with("top.soar")
            );
            let rule = h.ok("soar/rule", json!({"name": "sub*propose*b"}));
            assert!(
                rule["text"]
                    .as_str()
                    .unwrap()
                    .starts_with("sp {sub*propose*b"),
                "{kernel}: {rule}"
            );
            assert_eq!(rule["line"], 2);
            assert_eq!(rule["endLine"], 6);
            assert!(
                !rule.to_string().contains("not yet implemented"),
                "{kernel}: {rule}"
            );
            // A rule entered with `sp` differs from its file until the file
            // is sourced again.
            assert_eq!(rule["entered"], Value::Null);
            let edited = "sp {sub*propose*b (state <s> ^a 2) --> (<s> ^operator <o> +)}";
            h.ok("evaluate", json!({"expression": edited}));
            let rule = h.ok("soar/rule", json!({"name": "sub*propose*b"}));
            assert_eq!(rule["entered"], edited);
            let source = format!("source \"{}\"", top.to_str().unwrap().replace('\\', "/"));
            h.ok("evaluate", json!({"expression": source}));
            let rule = h.ok("soar/rule", json!({"name": "sub*propose*b"}));
            assert_eq!(rule["entered"], Value::Null);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[cfg(feature = "soar-rust")]
    #[test]
    fn embedded_soar_rust_steps_back_and_continues() {
        embedded_steps_back_and_continues("soar-rust", "Soar-Rust 0.");
    }

    /// A checkpoint saved from Soar-Rust-Lite, which the debugger no longer
    /// runs, is refused with a message that says so.
    #[test]
    fn old_soar_rust_lite_checkpoint_is_refused() {
        let file = std::env::temp_dir().join(format!("lite-cp-{}.json", std::process::id()));
        std::fs::write(
            &file,
            json!({
                "format": crate::checkpoint::FORMAT,
                "version": crate::checkpoint::FORMAT_VERSION,
                "kernel": "soar-rust-lite",
                "kernelName": "Soar-Rust-Lite 0.0.3 (embedded)",
                "agent": "soar",
                "decision": 3,
                "saved": 0,
                "steps": [],
            })
            .to_string(),
        )
        .unwrap();
        let mut h = Harness::new();
        let out = h.request("launch", json!({"checkpoint": file.to_str().unwrap()}));
        let r = response(&out[0]);
        assert!(!r.success);
        let message = r.message.clone().unwrap_or_default();
        assert!(message.contains("no longer runs"), "{message}");
        std::fs::remove_file(&file).unwrap();
    }

    #[cfg(feature = "soar-rust")]
    #[test]
    fn embedded_soar_rust_checkpoints() {
        embedded_checkpoints("soar-rust");
    }

    /// A checkpoint saved mid-run and restored in a new session puts the
    /// agent back exactly: the same working memory, and the same random
    /// choices from there on.
    #[cfg(feature = "soar-rust")]
    fn embedded_checkpoints(kernel: &str) {
        let dir = std::env::temp_dir().join(format!("{kernel}-checkpoint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("walk.soar");
        std::fs::write(
            &file,
            r#"
sp {propose*init (state <s> ^superstate nil -^count) --> (<s> ^operator <o> + =) (<o> ^name init)}
sp {apply*init (state <s> ^operator.name init) --> (<s> ^count 0)}
sp {propose*inc (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name inc ^n <c>)}
sp {propose*dec (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name dec ^n <c>)}
sp {apply*inc (state <s> ^operator <o> ^count <c>) (<o> ^name inc) --> (<s> ^count <c> - (+ <c> 1))}
sp {apply*dec (state <s> ^operator <o> ^count <c>) (<o> ^name dec) --> (<s> ^count <c> - (- <c> 1))}
"#,
        )
        .unwrap();
        let wm = |h: &mut Harness| -> Vec<String> {
            let state = h.ok("soar/state", json!({"refresh": true}));
            let mut w: Vec<String> = state["wmes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| format!("{} {} {} {}", w["id"], w["attr"], w["value"], w["timetag"]))
                .collect();
            w.sort();
            w
        };
        let ops = |h: &mut Harness, from: u64| -> Vec<String> {
            h.ok("soar/history", json!({"from": from, "to": from + 19}))["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["lines"][0]["name"].as_str().unwrap_or("").to_owned())
                .collect()
        };

        let mut a = Harness::empty();
        let body = a.ok(
            "launch",
            json!({"kernel": kernel, "source": file.to_str().unwrap()}),
        );
        assert_eq!(body["soar"]["checkpoints"], true, "{body}");
        a.ok("soar/run", json!({"unit": "decision", "count": 7}));
        a.wait_event("stopped");
        // A rule typed at the prompt, and a stop between phases.
        a.ok(
            "evaluate",
            json!({"expression": "sp {elaborate*big (state <s> ^count > 2) --> (<s> ^big yes)}"}),
        );
        a.ok("stepIn", json!({}));
        a.wait_event("stopped");
        a.ok("soar/run", json!({"unit": "decision", "count": 5}));
        a.wait_event("stopped");
        a.ok("stepIn", json!({}));
        a.wait_event("stopped");
        let path = dir.join("walk.checkpoint.json");
        let saved = a.ok(
            "soar/saveCheckpoint",
            json!({"path": path.to_str().unwrap()}),
        );
        assert_eq!(saved["steps"], 2, "{saved}");
        let wm_a = wm(&mut a);
        let info = a.ok(
            "soar/checkpointInfo",
            json!({"path": path.to_str().unwrap()}),
        );
        assert_eq!(info["kernel"], kernel);
        assert_eq!(info["decision"], saved["decision"]);

        let mut b = Harness::empty();
        let body = b.ok("launch", json!({"checkpoint": path.to_str().unwrap()}));
        assert_eq!(
            body["soar"]["checkpoint"]["decision"], saved["decision"],
            "{body}"
        );
        assert_eq!(body["soar"]["checkpoint"]["warnings"], json!([]), "{body}");
        let stopped = b.wait_event("stopped");
        assert_eq!(stopped["soar"]["decisions"]["1"], saved["decision"]);
        assert_eq!(wm(&mut b), wm_a);

        // From here both make the same choices.
        for h in [&mut a, &mut b] {
            h.ok("soar/run", json!({"unit": "decision", "count": 20}));
            h.wait_event("stopped");
        }
        let from = saved["decision"].as_u64().unwrap() + 1;
        let (oa, ob) = (ops(&mut a, from), ops(&mut b, from));
        assert!(oa.len() >= 19, "{oa:?}");
        assert_eq!(oa, ob);
        assert_eq!(wm(&mut a), wm(&mut b));

        // A checkpoint saved from the restored agent restores too.
        let again = dir.join("again.json");
        b.ok(
            "soar/saveCheckpoint",
            json!({"path": again.to_str().unwrap()}),
        );
        let mut c = Harness::empty();
        c.ok("launch", json!({"checkpoint": again.to_str().unwrap()}));
        c.wait_event("stopped");
        assert_eq!(wm(&mut c), wm(&mut b));

        // An edited source file is reported.
        std::fs::write(&file, "# changed\n").unwrap();
        let info = a.ok(
            "soar/checkpointInfo",
            json!({"path": path.to_str().unwrap()}),
        );
        assert_eq!(info["changedFiles"].as_array().unwrap().len(), 1, "{info}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attached_agents_have_no_checkpoints() {
        let mut h = Harness::new();
        let out = h.request("soar/saveCheckpoint", json!({"path": "/tmp/x.json"}));
        let r = response(&out[0]);
        assert!(!r.success);
        assert!(
            r.message
                .as_deref()
                .unwrap_or("")
                .contains("debugger started"),
            "{r:?}"
        );
    }

    #[cfg(feature = "soar-rust")]
    fn embedded_steps_back_and_continues(kernel: &str, name: &str) {
        let dir = std::env::temp_dir().join(format!("{kernel}-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("count.soar");
        std::fs::write(
            &file,
            r#"
sp {propose*init (state <s> ^superstate nil -^count) --> (<s> ^operator <o> + =) (<o> ^name init)}
sp {apply*init (state <s> ^operator.name init) --> (<s> ^count 0)}
sp {propose*inc (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name inc ^n <c>)}
sp {propose*dec (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name dec ^n <c>)}
sp {apply*inc (state <s> ^operator <o> ^count <c>) (<o> ^name inc) --> (<s> ^count <c> - (+ <c> 1))}
sp {apply*dec (state <s> ^operator <o> ^count <c>) (<o> ^name dec) --> (<s> ^count <c> - (- <c> 1))}
"#,
        )
        .unwrap();
        let mut h = Harness::empty();
        let body = h.ok(
            "launch",
            json!({"kernel": kernel, "source": file.to_str().unwrap(), "snapshotEvery": 4}),
        );
        assert!(
            body["soar"]["kernel"].as_str().unwrap().starts_with(name),
            "{body}"
        );
        let caps = h.wait_event("capabilities");
        assert_eq!(caps["capabilities"]["supportsStepBack"], true);
        // Soar-Rust has semantic and episodic memory, RL and chunking.
        let modules = h.ok("soar/modules", json!({}));
        for m in ["smem", "epmem", "rl", "chunking"] {
            assert_eq!(modules[m]["available"], true, "{m}: {modules}");
        }
        let init = h.ok("initialize", json!({"adapterID": "soar"}));
        assert_eq!(init["supportsStepBack"], true);

        h.ok("soar/run", json!({"unit": "decision", "count": 10}));
        h.wait_event("stopped");
        let first = h.ok("soar/history", json!({}));
        assert_eq!(first["last"], 10, "{first}");
        let ops = |hist: &Value| -> Vec<String> {
            hist["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["lines"][0]["name"].as_str().unwrap_or("").to_owned())
                .collect()
        };

        // One decision back.
        h.ok("stepBack", json!({}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["reason"], "step");
        assert_eq!(stopped["soar"]["decisions"]["1"], 9);
        let hist = h.ok("soar/history", json!({}));
        assert_eq!(hist["last"], 9);
        assert_eq!(hist["gaps"], json!([]), "{hist}");
        let then = h.ok("soar/state", json!({"decision": 9}));
        let now = h.ok("soar/state", json!({}));
        let tags = |v: &Value| -> Vec<u64> {
            let mut t: Vec<u64> = v["wmes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w["timetag"].as_u64().unwrap())
                .collect();
            t.sort_unstable();
            t
        };
        assert_eq!(tags(&then), tags(&now));

        // Back to 3, then forward again: the same operators.
        let r = h.ok("soar/restoreTo", json!({"decision": 3}));
        assert_eq!(r["decision"], 3);
        h.wait_event("stopped");
        h.ok("soar/run", json!({"unit": "decision", "count": 7}));
        h.wait_event("stopped");
        let again = h.ok("soar/history", json!({}));
        assert_eq!(again["gaps"], json!([]), "{again}");
        assert_eq!(ops(&again), ops(&first));
        let snaps = h.ok("soar/snapshots", json!({}));
        assert_eq!(snaps["earliest"], 0, "{snaps}");

        // Back to the latest breakpoint hit.
        h.ok(
            "soar/setBreakpoints",
            json!({"breakpoints": [{"kind": "decision", "decision": 6}]}),
        );
        h.ok("soar/restoreTo", json!({"decision": 5}));
        h.wait_event("stopped");
        h.ok("soar/run", json!({"unit": "decision", "count": 1}));
        h.wait_event("stopped");
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        h.wait_event("stopped");
        h.ok("reverseContinue", json!({}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["soar"]["decisions"]["1"], 6, "{stopped}");
        let t = h.ok("soar/trace", json!({"view": {"search": "Stepped back"}}));
        assert!(t["total"].as_u64().unwrap() >= 1, "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_looks_back_and_breakpoints_stop() {
        let mut h = Harness::new();
        h.ok("soar/run", json!({"unit": "decision", "count": 5}));
        h.wait_event("stopped");
        // Only the decisions show, though WME changes were recorded.
        let t = h.ok("soar/trace", json!({"view": {"kinds": ["wmeAdd"]}}));
        assert_eq!(t["total"], 0);
        let hist = h.ok("soar/history", json!({}));
        assert_eq!(hist["recording"], true);
        assert_eq!(hist["first"], 1);
        assert_eq!(hist["last"], 5);
        assert_eq!(hist["gaps"], json!([]), "{hist}");
        let records = hist["records"].as_array().unwrap();
        assert_eq!(records.len(), 5);
        assert_eq!(records[2]["lines"][0]["name"], "wait");
        assert_eq!(records[2]["changes"], 6);

        // Decision 2 as it was: O2 selected, its WMEs the ones added.
        let s = h.ok("soar/state", json!({"decision": 2}));
        assert_eq!(s["lookingBack"], true);
        assert_eq!(s["stack"][0]["operator"]["id"], "O2");
        let wmes = s["wmes"].as_array().unwrap();
        assert!(wmes.iter().any(|w| w["id"] == "O2" && w["attr"] == "name"));
        assert!(!wmes.iter().any(|w| w["id"] == "O3"));
        assert_eq!(s["added"].as_array().unwrap().len(), 3);
        assert_eq!(s["removed"][1]["value"], "O1");
        let now = h.ok("soar/state", json!({"marks": "decision"}));
        assert_eq!(now["since"], 4);
        assert_eq!(now["removed"].as_array().unwrap().len(), 3);

        // A breakpoint at decision 8 stops a run there.
        let set = h.ok(
            "soar/setBreakpoints",
            json!({"breakpoints": [{"kind": "decision", "decision": 8}, {"kind": "operator", "name": "nothing"}]}),
        );
        assert_eq!(set["breakpoints"][0]["id"], 1);
        h.ok("continue", json!({}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["reason"], "breakpoint", "{stopped}");
        assert_eq!(stopped["hitBreakpointIds"], json!([1]));
        assert_eq!(stopped["description"], "Decision 8");
        let d = stopped["soar"]["decisions"]["1"].as_u64().unwrap();
        assert!((8..=20).contains(&d), "stopped at {d}");
        let hist = h.ok("soar/history", json!({"from": 8, "to": 8}));
        assert_eq!(hist["records"][0]["hits"], json!([1]));
        let list = h.ok("soar/breakpoints", json!({}));
        assert_eq!(list["breakpoints"][0]["hits"], 1);

        // init-soar starts a new history.
        h.ok("soar/setBreakpoints", json!({"breakpoints": []}));
        h.ok("evaluate", json!({"expression": "init-soar"}));
        let hist = h.ok("soar/history", json!({}));
        assert_eq!(hist["records"].as_array().unwrap().len(), 0);
        h.ok("soar/rerunTo", json!({"decision": 3}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["soar"]["decisions"]["1"], 3);
        let s = h.ok("soar/state", json!({"decision": 3}));
        assert_eq!(s["stack"][0]["operator"]["id"], "O3");

        // Without recording, the kernel traces only what the user asked.
        h.ok("soar/setRecording", json!({"recording": false}));
        let out = h.ok(
            "evaluate",
            json!({"expression": "trace", "context": "watch"}),
        );
        assert!(
            out["result"].as_str().unwrap().contains("off   -w, --wmes"),
            "{out}"
        );
    }

    #[test]
    fn fast_execution_turns_off_trace_and_recording() {
        let mut h = Harness::new();
        h.ok("soar/run", json!({"unit": "decision", "count": 2}));
        h.wait_event("stopped");
        assert_eq!(h.ok("soar/history", json!({}))["last"], 2);
        assert_eq!(h.ok("soar/setFast", json!({"fast": true}))["fast"], true);
        let trace = |h: &mut Harness| {
            h.ok(
                "evaluate",
                json!({"expression": "trace", "context": "watch"}),
            )["result"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let t = trace(&mut h);
        assert!(t.contains("off   -d, --decisions"), "{t}");
        assert!(t.contains("off   -w, --wmes"), "{t}");
        h.ok("soar/run", json!({"unit": "decision", "count": 3}));
        let stopped = h.wait_event("stopped");
        assert_eq!(stopped["soar"]["decisions"]["1"], 5);
        let hist = h.ok("soar/history", json!({}));
        // Nothing recorded, though recording stays chosen.
        assert_eq!(hist["last"], 2);
        assert_eq!(hist["recording"], true);
        assert_eq!(hist["fast"], true);
        // A trace command keeps the user's settings but not the kernel's.
        h.ok(
            "evaluate",
            json!({"expression": "watch 1", "context": "repl"}),
        );
        assert!(trace(&mut h).contains("off   -d, --decisions"));
        h.ok("soar/setFast", json!({"fast": false}));
        let t = trace(&mut h);
        assert!(t.contains("on   -d, --decisions"), "{t}");
        assert!(t.contains("on   -w, --wmes"), "{t}");
        h.ok("soar/run", json!({"unit": "decision", "count": 1}));
        h.wait_event("stopped");
        assert_eq!(h.ok("soar/history", json!({}))["last"], 6);
    }

    #[test]
    fn completes_commands_rules_and_identifiers() {
        let mut h = Harness::new();
        let labels = |v: &Value| -> Vec<String> {
            v["targets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["label"].as_str().unwrap().to_owned())
                .collect()
        };
        let body = h.ok("completions", json!({"text": "ma", "column": 3}));
        assert!(labels(&body).contains(&"matches".to_owned()));
        let body = h.ok(
            "completions",
            json!({"text": "matches fake*p", "column": 15}),
        );
        assert_eq!(labels(&body), vec!["fake*propose*wait"]);
        assert_eq!(body["targets"][0]["start"], 8);

        h.ok("next", json!({}));
        h.wait_event("stopped");
        let body = h.ok("completions", json!({"text": "print O", "column": 8}));
        assert_eq!(labels(&body), vec!["O1"]);
    }

    #[test]
    fn exports_text() {
        let mut h = Harness::new();
        h.ok("evaluate", json!({"expression": "print s1"}));
        let body = h.ok("soar/traceExport", json!({"returnText": true}));
        assert_eq!(body["text"], "> print s1\n  fake: print s1\n");
    }

    #[test]
    fn disconnect_detaches() {
        let mut h = Harness::new();
        h.ok("disconnect", json!({}));
        assert!(h.session.is_disconnected());
        let out = h.request("evaluate", json!({"expression": "print s1"}));
        assert!(!response(&out[0]).success);
    }

    #[test]
    fn unknown_request_fails_cleanly() {
        let mut h = Harness::new();
        let out = h.request("launchRockets", Value::Null);
        let r = response(&out[0]);
        assert!(!r.success);
        assert!(r.message.as_deref().unwrap().contains("launchRockets"));
    }

    #[test]
    fn parses_help_and_alias_output() {
        let help = "Soar 9.6.50 Command List:\n\nalias\ncd\nfile-system\n\nTo read an in-depth description of the command:   help <command>\n";
        assert_eq!(parse_help(help), vec!["alias", "cd", "file-system"]);
        let alias = "=====\n   Soar Aliases   \n=====\n?          = help\nstop-soar  = soar stop\n";
        assert_eq!(parse_aliases(alias), vec!["?", "stop-soar"]);
    }
}
