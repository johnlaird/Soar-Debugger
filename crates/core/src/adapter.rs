//! Kernel adapters: the only part of the core that talks to a Soar kernel.
//!
//! Views and clients never reach a kernel directly; switching from Soar 9.6
//! to Soar-Rust changes only which [`KernelAdapter`] the session holds.
//!
//! Adapters are shared between threads: a run blocks the thread that asked
//! for it, while another thread can still stop it or type commands. Anything
//! the kernel reports on its own (trace output, runs starting and stopping,
//! agents coming and going) reaches the session through a [`Listener`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use thiserror::Error;

use crate::history::TraceSettings;
use crate::trace::{TraceItem, TraceKind, WmeRef};

/// How far a run request should go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunUnit {
    Phase,
    Decision,
    /// Until the next output command.
    Output,
    /// Run until stopped, halted or a breakpoint is hit.
    Forever,
}

/// A run request: a unit, how many of it, and whether every agent runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunRequest {
    pub unit: RunUnit,
    pub count: u64,
    /// Run only the named agent (`run --self`), not every agent.
    pub only_this_agent: bool,
}

impl RunRequest {
    pub fn new(unit: RunUnit, count: u64) -> Self {
        Self {
            unit,
            count,
            only_this_agent: false,
        }
    }

    /// The Soar command line for this request.
    pub fn command_line(&self) -> String {
        let mut line = String::from("run");
        match self.unit {
            RunUnit::Phase => line.push_str(&format!(" -p {}", self.count)),
            RunUnit::Decision => line.push_str(&format!(" -d {}", self.count)),
            RunUnit::Output => line.push_str(&format!(" -o {}", self.count)),
            RunUnit::Forever => {}
        }
        if self.only_this_agent {
            line.push_str(" --self");
        }
        line
    }
}

/// Errors an adapter can report.
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum AdapterError {
    #[error("no agent named {0}")]
    NoSuchAgent(String),
    #[error("kernel connection lost: {0}")]
    Disconnected(String),
    #[error("could not connect to the kernel: {0}")]
    Connect(String),
    #[error("{0}")]
    Command(String),
}

/// Information about the connected kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelInfo {
    /// For example "Soar 9.6.3" or "Soar-Rust 0.0.3 (embedded)".
    pub name: String,
    /// Whether the adapter can restore earlier decisions (embedded Soar-Rust).
    pub supports_step_back: bool,
}

/// What a command printed, and whether the kernel reported it as an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub text: String,
    pub is_error: bool,
}

impl CommandOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
        }
    }
}

/// Something the kernel reported without being asked.
#[derive(Debug, Clone, PartialEq)]
pub enum KernelEvent {
    /// Trace output from one agent, already parsed into items.
    Trace {
        agent: String,
        items: Vec<TraceItem>,
    },
    /// The kernel started running (any agent).
    RunStarted,
    /// The kernel stopped running.
    RunStopped,
    AgentCreated(String),
    AgentDestroyed(String),
    /// Another program attached to the kernel is about to run a command in
    /// an agent, and asked that the others be told (Visual Soar does).
    CommandFromOther {
        agent: String,
        command: String,
    },
    /// The connection closed or the kernel shut down.
    Disconnected(String),
    /// Something the user should know that is not trace, such as a message
    /// from the kernel that could not be read.
    Warning(String),
}

/// Receives kernel events. Called on the adapter's own threads, so it must
/// return quickly and must not call back into the adapter synchronously.
pub type Listener = Arc<dyn Fn(KernelEvent) + Send + Sync>;

/// A connection to one Soar kernel, which may hold several agents.
pub trait KernelAdapter: Send + Sync {
    fn kernel_info(&self) -> KernelInfo;

    /// Sets the function that receives kernel events, replacing any earlier one.
    fn set_listener(&self, listener: Listener);

    /// Names of the agents in the kernel.
    fn agents(&self) -> Result<Vec<String>, AdapterError>;

    /// Runs a command-line command (`print s1`, `source foo.soar`, `run 5`)
    /// in an agent and returns its output. A run command blocks until the
    /// run ends.
    fn execute(&self, agent: &str, command: &str) -> Result<CommandOutput, AdapterError>;

    /// Runs the agent (or every agent). Blocks until the run ends.
    fn run(&self, agent: &str, request: RunRequest) -> Result<CommandOutput, AdapterError> {
        self.execute(agent, &request.command_line())
    }

    /// Asks a running kernel to stop at the next safe point.
    fn stop(&self, agent: &str) -> Result<(), AdapterError> {
        self.execute(agent, "stop-soar").map(|_| ())
    }

    /// Asks the kernel to stop without waiting; false when the adapter
    /// cannot (then [`KernelAdapter::stop`] is called from another thread).
    fn request_stop(&self, _agent: &str) -> bool {
        false
    }

    /// Whether breakpoints want trace events handled before the kernel
    /// runs on (see the SML adapter).
    fn set_precise_stops(&self, _on: bool) {}

    /// The agent's decision count.
    fn decision_count(&self, agent: &str) -> Result<u64, AdapterError>;

    /// The phase the agent will run next (`input`, `propose`, `decide`,
    /// `apply` or `output`), when the kernel can say.
    fn current_phase(&self, _agent: &str) -> Result<Option<&'static str>, AdapterError> {
        Ok(None)
    }

    /// Creates a new agent in the kernel.
    fn create_agent(&self, name: &str) -> Result<(), AdapterError>;

    /// Turns Fast Execution on or off: when on, the kernel sends no trace
    /// events (and the embedded kernels take no snapshots), so a run costs
    /// about what it costs without the debugger.
    fn set_fast(&self, _on: bool) -> Result<(), AdapterError> {
        Ok(())
    }

    /// Puts the agent back as it was at the end of decision `decision`, so
    /// that running on continues from there (stage 6, embedded Soar-Rust).
    /// Returns the decision reached.
    fn restore(&self, _agent: &str, _decision: u64) -> Result<u64, AdapterError> {
        Err(AdapterError::Command(
            "this kernel cannot step back; start Soar-Rust for that".to_owned(),
        ))
    }

    /// The decisions the agent has snapshots of: restoring to one of them
    /// needs no replay.
    fn snapshots(&self, _agent: &str) -> Result<Vec<u64>, AdapterError> {
        Ok(Vec::new())
    }

    /// The names that the programs attached to the kernel go by, this
    /// debugger's included.
    fn clients(&self) -> Vec<String> {
        Vec::new()
    }

    /// Closes the connection. Later calls fail with `Disconnected`.
    fn disconnect(&self);
}

/// An in-memory kernel for tests and for running the app without Soar.
///
/// It starts with one agent, `soar1`. Each decision selects a `wait`
/// operator and, as its trace settings ask, also traces phases, a firing
/// and the WME changes. It understands `run` (with `-d`, `-p` and a count),
/// `stop-soar`, `watch N`, `trace` (with no arguments, or flags with an
/// optional `remove`), `print --all --name` and echoes anything else.
pub struct FakeKernel {
    state: Mutex<FakeState>,
    stop_requested: AtomicBool,
    listener: Mutex<Option<Listener>>,
    /// Delay between decisions of an unbounded run, so it can be stopped.
    forever_delay: Duration,
}

struct FakeState {
    agents: Vec<String>,
    decisions: HashMap<String, u64>,
    trace: TraceSettings,
    running: bool,
    connected: bool,
    /// Every command executed, with its agent, for tests.
    log: Vec<(String, String)>,
    /// The other programs attached to it.
    clients: Vec<String>,
}

impl Default for FakeKernel {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeKernel {
    pub const AGENT: &'static str = "soar1";
    /// An unbounded run stops by itself after this many decisions.
    pub const FOREVER_LIMIT: u64 = 2_000;

    pub fn new() -> Self {
        Self::with_delay(Duration::from_millis(5))
    }

    /// Has another program attached to the kernel, by the name it goes by.
    pub fn add_client(&self, name: &str) {
        self.state.lock().unwrap().clients.push(name.to_owned());
    }

    pub fn with_delay(forever_delay: Duration) -> Self {
        Self {
            state: Mutex::new(FakeState {
                agents: vec![Self::AGENT.to_owned()],
                decisions: HashMap::from([(Self::AGENT.to_owned(), 0)]),
                trace: TraceSettings::LEVEL_1,
                running: false,
                connected: true,
                log: Vec::new(),
                clients: Vec::new(),
            }),
            stop_requested: AtomicBool::new(false),
            listener: Mutex::new(None),
            forever_delay,
        }
    }

    /// The commands executed so far, with their agents.
    pub fn commands(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().log.clone()
    }

    fn emit(&self, event: KernelEvent) {
        let listener = self.listener.lock().unwrap().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    fn check(&self, agent: &str) -> Result<(), AdapterError> {
        let state = self.state.lock().unwrap();
        if !state.connected {
            return Err(AdapterError::Disconnected("closed".to_owned()));
        }
        if state.agents.iter().any(|a| a == agent) {
            Ok(())
        } else {
            Err(AdapterError::NoSuchAgent(agent.to_owned()))
        }
    }

    /// Runs `count` decisions (or phases, counted as decisions here).
    fn fake_run(&self, agent: &str, count: Option<u64>, phases: bool) -> CommandOutput {
        {
            let mut state = self.state.lock().unwrap();
            if state.running {
                return CommandOutput::error("The kernel is already running.");
            }
            state.running = true;
        }
        self.stop_requested.store(false, Ordering::SeqCst);
        self.emit(KernelEvent::RunStarted);
        let limit = count.unwrap_or(Self::FOREVER_LIMIT);
        let mut done = 0;
        let mut interrupted = false;
        while done < limit {
            if self.stop_requested.swap(false, Ordering::SeqCst) {
                interrupted = true;
                break;
            }
            let (decision, trace, agents) = {
                let mut state = self.state.lock().unwrap();
                let agents = state.agents.clone();
                for a in &agents {
                    *state.decisions.entry(a.clone()).or_default() += 1;
                }
                (state.decisions[agent], state.trace, agents)
            };
            for a in agents {
                self.emit(KernelEvent::Trace {
                    agent: a,
                    items: fake_decision_items(decision, &trace),
                });
            }
            done += 1;
            if count.is_none() {
                std::thread::sleep(self.forever_delay);
            }
        }
        if interrupted {
            self.emit(KernelEvent::Trace {
                agent: agent.to_owned(),
                items: vec![TraceItem::new(TraceKind::Message, "Interrupt received.")],
            });
        }
        self.state.lock().unwrap().running = false;
        self.emit(KernelEvent::RunStopped);
        let unit = if phases { "phase" } else { "decision cycle" };
        let plural = if done == 1 { "" } else { "s" };
        CommandOutput::ok(format!("--> {done} {unit}{plural} executed."))
    }
}

fn fake_decision_items(decision: u64, trace: &TraceSettings) -> Vec<TraceItem> {
    let mut items = Vec::new();
    let wme = |add: bool, t: u64, id: &str, attr: &str, value: String, acceptable: bool| {
        let kind = if add {
            TraceKind::WmeAdd
        } else {
            TraceKind::WmeRemove
        };
        let arrow = if add { "=>WM" } else { "<=WM" };
        TraceItem {
            wme: Some(WmeRef {
                timetag: t,
                id: id.to_owned(),
                attr: attr.to_owned(),
                value: value.clone(),
                acceptable,
            }),
            ..TraceItem::new(kind, format!("{arrow}: ({t}: {id} ^{attr} {value})"))
        }
    };
    // The WMEs of `fake_wm`: decision d replaces d-1's operator.
    let wme_changes = |add: bool, d: u64| {
        let t = 100 + 3 * d;
        vec![
            wme(add, t, "S1", "operator", format!("O{d}"), true),
            wme(add, t + 1, "S1", "operator", format!("O{d}"), false),
            wme(
                add,
                t + 2,
                &format!("O{d}"),
                "name",
                "wait".to_owned(),
                false,
            ),
        ]
    };
    if trace.phases {
        items.push(TraceItem::phase("propose"));
    }
    if trace.user_rules {
        items.push(TraceItem::firing("fake*propose*wait", false));
    }
    if trace.decisions {
        let id = format!("O{decision}");
        items.push(TraceItem::operator(decision, 1, &id, "wait"));
    }
    if trace.wmes {
        if decision > 1 {
            items.extend(wme_changes(false, decision - 1));
        }
        items.extend(wme_changes(true, decision));
    }
    if trace.phases {
        items.push(TraceItem::phase("apply"));
    }
    items
}

/// Reads `watch N` levels and `trace` flags into the fake's settings.
fn fake_trace(settings: &mut TraceSettings, args: &[&str]) -> Result<(), String> {
    if let [level] = args
        && let Ok(n) = level.parse::<u32>()
    {
        let firings = n >= 3;
        *settings = TraceSettings {
            decisions: n >= 1,
            phases: n >= 2,
            default_rules: firings,
            user_rules: firings,
            chunks: firings,
            justifications: firings,
            templates: firings,
            wmes: n >= 4,
            preferences: n >= 5,
        };
        return Ok(());
    }
    let mut i = 0;
    while i < args.len() {
        let on = args.get(i + 1) != Some(&"remove");
        let slot = match args[i] {
            "-d" | "--decisions" => &mut settings.decisions,
            "-p" | "--phases" => &mut settings.phases,
            "-D" | "--default-productions" => &mut settings.default_rules,
            "-u" | "--user-productions" => &mut settings.user_rules,
            "-c" | "--chunks" => &mut settings.chunks,
            "-j" | "--justifications" => &mut settings.justifications,
            "-T" | "--templates" => &mut settings.templates,
            "-w" | "--wmes" => &mut settings.wmes,
            "-r" | "--preferences" => &mut settings.preferences,
            other => return Err(format!("bad trace option: {other}")),
        };
        *slot = on;
        i += if on { 1 } else { 2 };
    }
    Ok(())
}

/// What `trace` prints, in Soar 9.6's layout.
fn fake_trace_report(s: &TraceSettings) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    format!(
        "Operator decisions and states   {}   -d, --decisions\nPhases   {}   -p, --phases\nDefault rules   {}   -D, --default\nUser rules   {}   -u, --user\nChunks   {}   -c, --chunks\nJustifications   {}   -j, --justifications\nTemplates   {}   -T, --template\nWME additions and removals   {}   -w, --wmes\nPreferences   {}   -r, --preferences\n",
        on(s.decisions),
        on(s.phases),
        on(s.default_rules),
        on(s.user_rules),
        on(s.chunks),
        on(s.justifications),
        on(s.templates),
        on(s.wmes),
        on(s.preferences)
    )
}

/// The fake agent's two rules, as `print` shows them.
fn fake_rule(name: &str) -> String {
    if name.contains("apply") {
        format!(
            "sp {{{name}\n    (state <s> ^superstate nil ^operator <o>)\n    (<o> ^name wait)\n    -->\n    (<s> ^waited yes)\n}}\n"
        )
    } else {
        format!(
            "sp {{{name}\n    (state <s> ^superstate nil)\n    -->\n    (<s> ^operator <o> +)\n    (<o> ^name wait)\n}}\n"
        )
    }
}

/// The fake agent's working memory after `decision` decisions: a top state
/// with io links, and the selected `wait` operator.
fn fake_wm(decision: u64) -> String {
    let mut out = String::from(
        "(1: S1 ^io I1)\n(2: S1 ^superstate nil)\n(3: S1 ^type state)\n  (4: I1 ^input-link I2)\n  (5: I1 ^output-link I3)\n",
    );
    if decision > 0 {
        let t = 100 + 3 * decision;
        out.insert_str(
            0,
            &format!(
                "({t}: S1 ^operator O{decision} +)\n({}: S1 ^operator O{decision})\n",
                t + 1
            ),
        );
        out.push_str(&format!("  ({}: O{decision} ^name wait)\n", t + 2));
    }
    out
}

impl KernelAdapter for FakeKernel {
    fn clients(&self) -> Vec<String> {
        self.state.lock().unwrap().clients.clone()
    }

    fn kernel_info(&self) -> KernelInfo {
        KernelInfo {
            name: "Fake kernel".to_owned(),
            supports_step_back: false,
        }
    }

    fn set_listener(&self, listener: Listener) {
        *self.listener.lock().unwrap() = Some(listener);
    }

    fn agents(&self) -> Result<Vec<String>, AdapterError> {
        let state = self.state.lock().unwrap();
        if !state.connected {
            return Err(AdapterError::Disconnected("closed".to_owned()));
        }
        Ok(state.agents.clone())
    }

    fn execute(&self, agent: &str, command: &str) -> Result<CommandOutput, AdapterError> {
        self.check(agent)?;
        self.state
            .lock()
            .unwrap()
            .log
            .push((agent.to_owned(), command.to_owned()));
        let words: Vec<&str> = command.split_whitespace().collect();
        match words.as_slice() {
            [] => Ok(CommandOutput::error("empty command")),
            ["run", rest @ ..] => {
                let phases = rest.contains(&"-p");
                let count = rest.iter().find_map(|w| w.parse::<u64>().ok());
                let bounded = count.is_some() || rest.iter().any(|w| matches!(*w, "-d" | "-p"));
                Ok(self.fake_run(
                    agent,
                    if bounded {
                        Some(count.unwrap_or(1))
                    } else {
                        None
                    },
                    phases,
                ))
            }
            ["stop-soar" | "stop" | "interrupt", ..] => {
                self.stop_requested.store(true, Ordering::SeqCst);
                Ok(CommandOutput::ok(""))
            }
            ["trace"] => Ok(CommandOutput::ok(fake_trace_report(
                &self.state.lock().unwrap().trace,
            ))),
            ["watch" | "w" | "trace", args @ ..] => {
                let mut state = self.state.lock().unwrap();
                match fake_trace(&mut state.trace, args) {
                    Ok(()) => Ok(CommandOutput::ok("")),
                    Err(e) => Ok(CommandOutput::error(e)),
                }
            }
            ["init-soar"] => {
                let mut state = self.state.lock().unwrap();
                for d in state.decisions.values_mut() {
                    *d = 0;
                }
                Ok(CommandOutput::ok("Agent reinitialized."))
            }
            ["print", "--filename", "--name", "--user"] => Ok(CommandOutput::ok(
                "_unknown_: fake*propose*wait \n_unknown_: fake*apply*wait \n",
            )),
            ["print", "--filename", "--name", _] => Ok(CommandOutput::ok("")),
            ["print", "--filename", rule] if rule.starts_with("fake*") => Ok(CommandOutput::ok(
                format!("# source file: _unknown_\n{}", fake_rule(rule)),
            )),
            ["print", "--full", "--all"] => Ok(CommandOutput::ok(format!(
                "{}\n{}",
                fake_rule("fake*propose*wait"),
                fake_rule("fake*apply*wait")
            ))),
            ["firing-counts", rest @ ..] => {
                let d = self.state.lock().unwrap().decisions[agent];
                let mut out = String::new();
                if rest.is_empty() || rest == ["fake*propose*wait"] {
                    out.push_str(&format!("{d:>6}:  fake*propose*wait\n"));
                }
                if rest.is_empty() || rest == ["fake*apply*wait"] {
                    out.push_str("     0:  fake*apply*wait\n");
                }
                Ok(CommandOutput::ok(out))
            }
            // A kernel built without episodic memory, RL or chunking.
            // Semantic memory is there but off.
            ["epmem" | "rl" | "chunk" | "explain", ..] => Ok(CommandOutput::error(format!(
                "unknown command: {}",
                words[0]
            ))),
            ["smem"] => Ok(CommandOutput::ok("Enabled     off\n")),
            ["stats"] => {
                let d = self.state.lock().unwrap().decisions[agent];
                Ok(CommandOutput::ok(format!(
                    "2 productions (0 default, 2 user, 0 chunks)\n{d} decisions\n\
                     {d} production firings\nWM size: 7 current, 7.000 mean, 7 maximum\n"
                )))
            }
            ["matches", .., "fake*propose*wait"] => Ok(CommandOutput::ok(
                "   1 (state <s> ^superstate nil)\n\n1 complete matches.\n*** Complete Matches ***\n(2: S1 ^superstate nil)\n \n",
            )),
            ["matches", .., "fake*apply*wait"] => Ok(CommandOutput::ok(
                "   1 (state <s> ^superstate nil)\n>>>> (<s> ^operator <o>)\n*** Matches For Left ***\n(2: S1 ^superstate nil)\n \n*** Matches for Right ***\n \n     (<o> ^name wait)\n\n0 complete matches.\n",
            )),
            ["production", "break", ..] => Ok(CommandOutput::ok("")),
            ["sp", ..] => Ok(CommandOutput::ok("*")),
            ["print", "--all", "--name"] => Ok(CommandOutput::ok(
                "fake*propose*wait \nfake*apply*wait \n".to_owned(),
            )),
            ["print", "--stack"] => {
                let d = self.state.lock().unwrap().decisions[agent];
                let mut out = String::from("      : ==>S: S1 \n");
                if d > 0 {
                    out.push_str(&format!("      :    O: O{d} (wait)\n"));
                }
                Ok(CommandOutput::ok(out))
            }
            ["print", "--internal", ..] => {
                let d = self.state.lock().unwrap().decisions[agent];
                Ok(CommandOutput::ok(fake_wm(d)))
            }
            ["preferences", "S1", "operator", ..] => {
                let d = self.state.lock().unwrap().decisions[agent];
                let mut out = String::from("\nPreferences for S1 ^operator:\n\n");
                if d > 0 {
                    out.push_str(&format!(
                        "acceptables:\n  O{d} (wait) +  :I \n    From fake*propose*wait\n\n"
                    ));
                }
                Ok(CommandOutput::ok(out))
            }
            ["preferences", id, attr, ..] => Ok(CommandOutput::ok(format!(
                "\nPreferences for {id} ^{attr}:\n\nacceptables:\n  This is probably an io- or arch-wme and does not have preferences\n"
            ))),
            ["source", file] => Ok(CommandOutput::error(format!(
                "Could not open file\n\t{file}:1\nError while sourcing file"
            ))),
            _ => Ok(CommandOutput::ok(format!("fake: {}", command.trim()))),
        }
    }

    fn decision_count(&self, agent: &str) -> Result<u64, AdapterError> {
        self.check(agent)?;
        Ok(self.state.lock().unwrap().decisions[agent])
    }

    /// Like Soar, which stops a run before the apply phase.
    fn current_phase(&self, agent: &str) -> Result<Option<&'static str>, AdapterError> {
        Ok(Some(if self.decision_count(agent)? == 0 {
            "input"
        } else {
            "apply"
        }))
    }

    fn create_agent(&self, name: &str) -> Result<(), AdapterError> {
        {
            let mut state = self.state.lock().unwrap();
            if state.agents.iter().any(|a| a == name) {
                return Err(AdapterError::Command(format!(
                    "agent {name} already exists"
                )));
            }
            state.agents.push(name.to_owned());
            state.decisions.insert(name.to_owned(), 0);
        }
        self.emit(KernelEvent::AgentCreated(name.to_owned()));
        Ok(())
    }

    fn disconnect(&self) {
        self.state.lock().unwrap().connected = false;
        self.emit(KernelEvent::Disconnected(
            "closed by the debugger".to_owned(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_request_command_lines() {
        assert_eq!(
            RunRequest::new(RunUnit::Decision, 1).command_line(),
            "run -d 1"
        );
        assert_eq!(
            RunRequest::new(RunUnit::Phase, 3).command_line(),
            "run -p 3"
        );
        assert_eq!(RunRequest::new(RunUnit::Forever, 0).command_line(), "run");
        let mut r = RunRequest::new(RunUnit::Output, 1);
        r.only_this_agent = true;
        assert_eq!(r.command_line(), "run -o 1 --self");
    }

    #[test]
    fn fake_kernel_counts_decisions_and_traces() {
        let k = FakeKernel::new();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        k.set_listener(Arc::new(move |e| sink.lock().unwrap().push(e)));
        let out = k
            .run("soar1", RunRequest::new(RunUnit::Decision, 2))
            .unwrap();
        assert_eq!(out.text, "--> 2 decision cycles executed.");
        assert_eq!(k.decision_count("soar1"), Ok(2));
        let events = events.lock().unwrap();
        assert_eq!(events.first(), Some(&KernelEvent::RunStarted));
        assert_eq!(events.last(), Some(&KernelEvent::RunStopped));
        assert_eq!(events.len(), 4);
    }

    #[test]
    fn fake_kernel_stops_an_unbounded_run() {
        let k = Arc::new(FakeKernel::new());
        let runner = {
            let k = k.clone();
            std::thread::spawn(move || k.execute("soar1", "run").unwrap())
        };
        std::thread::sleep(Duration::from_millis(30));
        k.stop("soar1").unwrap();
        let out = runner.join().unwrap();
        let n = k.decision_count("soar1").unwrap();
        assert!(
            n > 0 && n < FakeKernel::FOREVER_LIMIT,
            "ran {n} decisions: {out:?}"
        );
    }

    #[test]
    fn fake_kernel_rejects_unknown_agent() {
        let k = FakeKernel::new();
        assert_eq!(
            k.execute("nobody", "print s1"),
            Err(AdapterError::NoSuchAgent("nobody".to_owned()))
        );
    }
}
