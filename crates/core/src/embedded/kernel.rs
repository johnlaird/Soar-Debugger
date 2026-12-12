// The embedded kernel's adapter. `embedded/mod.rs` includes this file once
// for each kernel, in a module that names the kernel's crate `soar` and sets
// `PRODUCT` (for messages) and `THREAD` (the worker thread's name).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use soar::cli::Agent;
use soar::cli::run::{RunEv, RunPos};

use super::SnapshotPolicy;

use crate::adapter::{
    AdapterError, CommandOutput, KernelAdapter, KernelEvent, KernelInfo, Listener,
};
use crate::history;
use crate::sml::trace_xml;
use crate::trace::{TraceItem, TraceKind};
use crate::sml::xml::Element;

/// The kernel's run-event hook.
type RunHook = Box<dyn FnMut(&mut Agent, RunEv)>;

type Reply<T> = mpsc::Sender<Result<T, AdapterError>>;

enum Job {
    Execute(String, String, Reply<CommandOutput>),
    Create(String, Reply<()>),
    Restore(String, u64, Reply<u64>),
    Snapshots(String, Reply<Vec<u64>>),
}

/// Shared between the adapter and its worker.
struct Shared {
    listener: Mutex<Option<Listener>>,
    stop: AtomicBool,
    /// A run is going on: a stop asked for at any other time is ignored,
    /// so that it cannot stop the next run.
    running: AtomicBool,
    /// Agent names, in creation order.
    agents: Mutex<Vec<String>>,
    /// Each agent's decision count.
    decisions: Mutex<HashMap<String, u64>>,
    /// The phase each agent will run next.
    phases: Mutex<HashMap<String, &'static str>>,
    /// Fast Execution: no XML trace and no snapshots during runs.
    fast: AtomicBool,
}

impl Shared {
    /// Records where `a` is: its decision count and the phase it runs next.
    fn note(&self, name: &str, a: &Agent) {
        self.decisions
            .lock()
            .unwrap()
            .insert(name.to_owned(), a.dec_phases);
        self.phases
            .lock()
            .unwrap()
            .insert(name.to_owned(), phase_name(a.pos()));
    }

    fn emit(&self, event: KernelEvent) {
        let listener = self.listener.lock().unwrap().clone();
        if let Some(l) = listener {
            l(event);
        }
    }
}

/// The debugger's name for a kernel phase.
fn phase_name(p: RunPos) -> &'static str {
    match p {
        RunPos::Input => "input",
        RunPos::Propose => "propose",
        RunPos::Decision => "decide",
        RunPos::Apply => "apply",
        RunPos::Output => "output",
    }
}

/// An adapter for the kernel running in the debugger's own process.
pub struct EmbeddedAdapter {
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    shared: Arc<Shared>,
}

impl EmbeddedAdapter {
    /// Starts the worker with one agent named `agent`.
    pub fn start(agent: &str, policy: SnapshotPolicy) -> Result<Self, AdapterError> {
        let shared = Arc::new(Shared {
            listener: Mutex::new(None),
            stop: AtomicBool::new(false),
            running: AtomicBool::new(false),
            agents: Mutex::new(Vec::new()),
            decisions: Mutex::new(HashMap::new()),
            phases: Mutex::new(HashMap::new()),
            fast: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name(THREAD.into())
                .spawn(move || Worker::new(shared, policy).serve(&rx))
                .map_err(|e| AdapterError::Connect(e.to_string()))?;
        }
        let adapter = Self {
            jobs: Mutex::new(Some(tx)),
            shared,
        };
        adapter.create_agent(agent)?;
        Ok(adapter)
    }

    fn ask<T>(&self, job: impl FnOnce(Reply<T>) -> Job) -> Result<T, AdapterError> {
        let (tx, rx) = mpsc::channel();
        {
            let jobs = self.jobs.lock().unwrap();
            let sender = jobs
                .as_ref()
                .ok_or_else(|| AdapterError::Disconnected("closed by the debugger".into()))?;
            sender
                .send(job(tx))
                .map_err(|_| AdapterError::Disconnected(format!("{PRODUCT} stopped")))?;
        }
        rx.recv()
            .map_err(|_| AdapterError::Disconnected(format!("{PRODUCT} stopped")))?
    }

    fn check(&self, agent: &str) -> Result<(), AdapterError> {
        if self
            .shared
            .agents
            .lock()
            .unwrap()
            .iter()
            .any(|a| a == agent)
        {
            Ok(())
        } else {
            Err(AdapterError::NoSuchAgent(agent.to_owned()))
        }
    }
}

impl KernelAdapter for EmbeddedAdapter {
    fn kernel_info(&self) -> KernelInfo {
        KernelInfo {
            name: format!("{PRODUCT} {} (embedded)", soar::VERSION),
            supports_step_back: true,
        }
    }

    fn set_listener(&self, listener: Listener) {
        *self.shared.listener.lock().unwrap() = Some(listener);
    }

    fn agents(&self) -> Result<Vec<String>, AdapterError> {
        Ok(self.shared.agents.lock().unwrap().clone())
    }

    fn execute(&self, agent: &str, command: &str) -> Result<CommandOutput, AdapterError> {
        self.check(agent)?;
        let (agent, command) = (agent.to_owned(), command.to_owned());
        self.ask(|r| Job::Execute(agent, command, r))
    }

    fn stop(&self, _agent: &str) -> Result<(), AdapterError> {
        if self.shared.running.load(Ordering::SeqCst) {
            self.shared.stop.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn request_stop(&self, agent: &str) -> bool {
        self.stop(agent).is_ok()
    }

    fn decision_count(&self, agent: &str) -> Result<u64, AdapterError> {
        self.check(agent)?;
        Ok(self
            .shared
            .decisions
            .lock()
            .unwrap()
            .get(agent)
            .copied()
            .unwrap_or(0))
    }

    fn current_phase(&self, agent: &str) -> Result<Option<&'static str>, AdapterError> {
        self.check(agent)?;
        Ok(self.shared.phases.lock().unwrap().get(agent).copied())
    }

    fn create_agent(&self, name: &str) -> Result<(), AdapterError> {
        let name = name.to_owned();
        self.ask(|r| Job::Create(name, r))
    }

    fn restore(&self, agent: &str, decision: u64) -> Result<u64, AdapterError> {
        self.check(agent)?;
        let agent = agent.to_owned();
        self.ask(|r| Job::Restore(agent, decision, r))
    }

    fn snapshots(&self, agent: &str) -> Result<Vec<u64>, AdapterError> {
        self.check(agent)?;
        let agent = agent.to_owned();
        self.ask(|r| Job::Snapshots(agent, r))
    }

    fn set_fast(&self, on: bool) -> Result<(), AdapterError> {
        self.shared.fast.store(on, Ordering::SeqCst);
        Ok(())
    }

    fn disconnect(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Dropping the sender ends the worker once its current job is done.
        if self.jobs.lock().unwrap().take().is_some() {
            self.shared
                .emit(KernelEvent::Disconnected("closed by the debugger".into()));
        }
    }
}

impl Drop for EmbeddedAdapter {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

/// One agent on the worker.
struct Slot {
    name: String,
    agent: Agent,
    snaps: Rc<RefCell<Snapshots>>,
    /// Events are not reported while a restore replays decisions.
    quiet: Rc<Cell<bool>>,
}

/// An agent's snapshots, oldest first.
struct Snapshots {
    list: Vec<(u64, Agent)>,
    policy: SnapshotPolicy,
    /// A command changed the agent since the last snapshot.
    dirty: bool,
}

impl Snapshots {
    fn take(&mut self, a: &Agent) {
        let d = a.dec_phases;
        self.list.retain(|(s, _)| *s != d);
        let i = self.list.partition_point(|(s, _)| *s < d);
        let mut copy = Agent::new();
        copy_state(&mut copy, a);
        self.list.insert(i, (d, copy));
        self.dirty = false;
        if self.list.len() > self.policy.keep.max(2) {
            // Thin the older half: keep the first, drop every other one.
            let half = self.list.len() / 2;
            let mut i = 0;
            self.list.retain(|_| {
                let keep = i == 0 || i >= half || i % 2 == 0;
                i += 1;
                keep
            });
        }
    }

    fn has(&self, d: u64) -> bool {
        self.list.iter().any(|(s, _)| *s == d)
    }
}

/// Copies what a run depends on from `src` to `dst`. Settings the user
/// chose (trace levels, print depth, aliases) are left as they are, and so
/// are the agent's hooks.
fn copy_state(dst: &mut Agent, src: &Agent) {
    dst.k = src.k.clone();
    dst.ord = src.ord.clone();
    dst.pm = src.pm.clone();
    dst.last_dc = src.last_dc;
    dst.last_fc = src.last_fc;
    dst.dec_phases = src.dec_phases;
    dst.out_gen = src.out_gen;
    dst.out_nil = src.out_nil;
    dst.cli_adds = src.cli_adds;
    dst.cli_wmes = src.cli_wmes.clone();
    dst.last_out = src.last_out.clone();
    dst.in_phase = src.in_phase;
    dst.maxs = src.maxs.clone();
    dst.pending_out = src.pending_out;
    dst.defer_out = src.defer_out;
}

struct Worker {
    shared: Arc<Shared>,
    policy: SnapshotPolicy,
    slots: Vec<Slot>,
}

impl Worker {
    fn new(shared: Arc<Shared>, policy: SnapshotPolicy) -> Self {
        Self {
            shared,
            policy,
            slots: Vec::new(),
        }
    }

    fn serve(mut self, jobs: &mpsc::Receiver<Job>) {
        while let Ok(job) = jobs.recv() {
            match job {
                Job::Execute(agent, line, r) => {
                    let _ = r.send(self.execute(&agent, &line));
                }
                Job::Create(name, r) => {
                    let _ = r.send(self.create(&name));
                }
                Job::Restore(agent, d, r) => {
                    let _ = r.send(self.restore(&agent, d));
                }
                Job::Snapshots(agent, r) => {
                    let _ = r.send(
                        self.slot(&agent)
                            .map(|s| s.snaps.borrow().list.iter().map(|(d, _)| *d).collect()),
                    );
                }
            }
        }
    }

    fn slot(&mut self, name: &str) -> Result<&mut Slot, AdapterError> {
        self.slots
            .iter_mut()
            .find(|s| s.name == name)
            .ok_or_else(|| AdapterError::NoSuchAgent(name.to_owned()))
    }

    fn create(&mut self, name: &str) -> Result<(), AdapterError> {
        if self.slots.iter().any(|s| s.name == name) {
            return Err(AdapterError::Command(format!(
                "agent {name} already exists"
            )));
        }
        let mut agent = Agent::new();
        agent.xml_on = true;
        let snaps = Rc::new(RefCell::new(Snapshots {
            list: Vec::new(),
            policy: self.policy,
            dirty: true,
        }));
        let quiet = Rc::new(Cell::new(false));
        agent.run_hook = Some(run_hook(
            name.to_owned(),
            self.shared.clone(),
            snaps.clone(),
            quiet.clone(),
        ));
        self.slots.push(Slot {
            name: name.to_owned(),
            agent,
            snaps,
            quiet,
        });
        self.shared.agents.lock().unwrap().push(name.to_owned());
        self.shared.note(name, &self.slots.last().unwrap().agent);
        self.shared.emit(KernelEvent::AgentCreated(name.to_owned()));
        Ok(())
    }

    fn execute(&mut self, name: &str, line: &str) -> Result<CommandOutput, AdapterError> {
        let shared = self.shared.clone();
        let slot = self.slot(name)?;
        let (printed, result, err) = slot.agent.execute_sml(line);
        // Fast Execution has no XML trace: the agent's own printing
        // (`write`) during a run is all the kernel printed.
        let fast_prints: Vec<TraceItem> =
            if is_run_line(line) && shared.fast.load(Ordering::SeqCst) {
                printed
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| TraceItem::new(TraceKind::Print, l))
                    .collect()
            } else {
                Vec::new()
            };
        // A run's printing came through the XML trace; any other command's
        // printing is part of its result.
        let mut text = if printed.is_empty() || is_run_line(line) {
            result
        } else {
            printed + &result
        };
        if text.ends_with('\n') && !text.ends_with("\n\n") {
            text.pop();
        }
        flush_xml(&mut slot.agent, name, &shared, false);
        if !fast_prints.is_empty() {
            shared.emit(KernelEvent::Trace {
                agent: name.to_owned(),
                items: fast_prints,
            });
        }
        if history::resets_agent(line) {
            slot.snaps.borrow_mut().list.clear();
            slot.snaps.borrow_mut().dirty = true;
        } else if !is_run_line(line) && !history::is_read_only(line) {
            slot.snaps.borrow_mut().dirty = true;
        }
        shared.note(name, &slot.agent);
        Ok(if err {
            CommandOutput::error(text)
        } else {
            CommandOutput::ok(text)
        })
    }

    /// Restores the agent to the end of decision `d`.
    fn restore(&mut self, name: &str, d: u64) -> Result<u64, AdapterError> {
        let shared = self.shared.clone();
        let slot = self.slot(name)?;
        let now = slot.agent.dec_phases;
        if d > now || (d == now && !matches!(slot.agent.pos(), RunPos::Input)) {
            return Err(AdapterError::Command(format!(
                "decision {d} has not ended yet (the agent is at {now})"
            )));
        }
        let from = {
            let mut snaps = slot.snaps.borrow_mut();
            let Some((s, snap)) = snaps.list.iter().rev().find(|(s, _)| *s <= d) else {
                return Err(AdapterError::Command(format!(
                    "no snapshot at or before decision {d}"
                )));
            };
            let s = *s;
            copy_state(&mut slot.agent, snap);
            snaps.list.retain(|(x, _)| *x <= d);
            snaps.dirty = false;
            s
        };
        slot.agent.xml_msgs.clear();
        slot.agent.out.clear();
        shared.stop.store(false, Ordering::SeqCst);
        slot.quiet.set(true);
        if from < d {
            let _ = slot.agent.execute_sml(&format!("run -d {}", d - from));
        }
        // On to the end of the decision's cycle, where its output phase ends
        // and the next input phase would begin (a run stops earlier, before
        // the apply phase).
        for _ in 0..8 {
            if matches!(slot.agent.pos(), RunPos::Input) || slot.agent.k.system_halted {
                break;
            }
            let _ = slot.agent.execute_sml("run -p 1");
        }
        slot.agent.xml_msgs.clear();
        slot.quiet.set(false);
        let reached = slot.agent.dec_phases;
        shared.note(name, &slot.agent);
        if reached != d {
            return Err(AdapterError::Command(format!(
                "replay from decision {from} stopped at {reached}, not {d}"
            )));
        }
        Ok(reached)
    }
}

/// The agent's run events: the XML trace, run start and stop, stopping
/// when asked, and snapshots.
fn run_hook(
    name: String,
    shared: Arc<Shared>,
    snaps: Rc<RefCell<Snapshots>>,
    quiet: Rc<Cell<bool>>,
) -> RunHook {
    Box::new(move |a: &mut Agent, e: RunEv| {
        let silent = quiet.get();
        let fast = !silent && shared.fast.load(Ordering::Relaxed);
        a.xml_on = !fast;
        match e {
            RunEv::Start => {
                {
                    // Even in Fast Execution: stepping back to before the run
                    // replays from here.
                    let mut s = snaps.borrow_mut();
                    if s.dirty || !s.has(a.dec_phases) {
                        s.take(a);
                    }
                }
                if !silent {
                    shared.stop.store(false, Ordering::SeqCst);
                    shared.running.store(true, Ordering::SeqCst);
                    shared.emit(KernelEvent::RunStarted);
                }
            }
            RunEv::Interrupt => {}
            RunEv::AfterOutput if fast => {}
            RunEv::AfterOutput => {
                flush_xml(a, &name, &shared, silent);
                shared.note(&name, a);
                let mut s = snaps.borrow_mut();
                let every = s.policy.every.max(1);
                if a.dec_phases % every == 0 && !s.has(a.dec_phases) {
                    s.take(a);
                }
            }
            RunEv::End => {
                flush_xml(a, &name, &shared, silent);
                shared.note(&name, a);
            }
            RunEv::Reinit => {
                a.xml_flush();
                flush_xml(a, &name, &shared, silent);
            }
            RunEv::Stop if !silent => {
                shared.running.store(false, Ordering::SeqCst);
                shared.stop.store(false, Ordering::SeqCst);
                shared.emit(KernelEvent::RunStopped);
            }
            _ => {}
        }
        // Only while the run goes on: the kernel clears the stop before its
        // End and Stop events, and setting it then would stop the next run
        // before it began.
        if !silent
            && !matches!(e, RunEv::End | RunEv::Stop | RunEv::Reinit)
            && shared.stop.load(Ordering::SeqCst)
        {
            a.k.stop_soar = true;
        }
    })
}

/// Reports the XML trace messages the agent has flushed.
fn flush_xml(a: &mut Agent, name: &str, shared: &Shared, silent: bool) {
    let msgs = std::mem::take(&mut a.xml_msgs);
    if silent {
        return;
    }
    for m in msgs {
        let Ok(el) = Element::parse(&m) else { continue };
        let items = trace_xml::parse_trace(&el);
        if !items.is_empty() {
            shared.emit(KernelEvent::Trace {
                agent: name.to_owned(),
                items,
            });
        }
    }
}

/// Whether a command line runs the agent (as the kernel's SML server tells).
fn is_run_line(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|t| matches!(t, "run" | "r" | "step" | "s" | "d") || t.starts_with("run"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{TraceItem, TraceKind};
    use std::time::Duration;

    const AGENT: &str = r#"
sp {propose*init (state <s> ^superstate nil -^count) --> (<s> ^operator <o> + =) (<o> ^name init)}
sp {apply*init (state <s> ^operator.name init) --> (<s> ^count 0)}
sp {propose*inc (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name inc ^n <c>)}
sp {propose*dec (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name dec ^n <c>)}
sp {apply*inc (state <s> ^operator <o> ^count <c>) (<o> ^name inc) --> (<s> ^count <c> - (+ <c> 1))}
sp {apply*dec (state <s> ^operator <o> ^count <c>) (<o> ^name dec) --> (<s> ^count <c> - (- <c> 1))}
"#;

    fn adapter(every: u64) -> (EmbeddedAdapter, Arc<Mutex<Vec<KernelEvent>>>) {
        let a = EmbeddedAdapter::start("soar", SnapshotPolicy { every, keep: 200 }).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        a.set_listener(Arc::new(move |e| sink.lock().unwrap().push(e)));
        for line in AGENT.lines().filter(|l| !l.trim().is_empty()) {
            let out = a.execute("soar", line).unwrap();
            assert!(!out.is_error, "{}", out.text);
        }
        (a, events)
    }

    fn count(a: &EmbeddedAdapter) -> String {
        a.execute("soar", "print s1 ^count").unwrap().text
    }

    /// The operator names chosen, one decision at a time.
    fn walk(a: &EmbeddedAdapter, n: usize) -> Vec<String> {
        (0..n)
            .map(|_| {
                a.execute("soar", "run -d 1").unwrap();
                count(a)
            })
            .collect()
    }

    #[test]
    fn runs_and_traces() {
        let (a, events) = adapter(10);
        assert!(a.kernel_info().supports_step_back);
        assert_eq!(a.agents().unwrap(), vec!["soar".to_owned()]);
        a.execute("soar", "run -d 3").unwrap();
        assert_eq!(a.decision_count("soar").unwrap(), 3);
        let events = events.lock().unwrap();
        assert!(matches!(events.first(), Some(KernelEvent::RunStarted)));
        assert!(matches!(events.last(), Some(KernelEvent::RunStopped)));
        let items: Vec<&TraceItem> = events
            .iter()
            .filter_map(|e| match e {
                KernelEvent::Trace { items, .. } => Some(items),
                _ => None,
            })
            .flatten()
            .collect();
        let decisions: Vec<u64> = items
            .iter()
            .filter(|i| i.kind() == TraceKind::Decision)
            .filter_map(|i| i.decision)
            .collect();
        assert_eq!(decisions, vec![1, 2, 3]);
    }

    #[test]
    fn reports_the_phase_it_runs_next() {
        let (a, _) = adapter(10);
        assert_eq!(a.current_phase("soar").unwrap(), Some("input"));
        a.execute("soar", "run -p 1").unwrap();
        assert_eq!(a.current_phase("soar").unwrap(), Some("propose"));
        a.execute("soar", "run -p 1").unwrap();
        assert_eq!(a.current_phase("soar").unwrap(), Some("decide"));
        a.execute("soar", "run -d 2").unwrap();
        assert_eq!(a.current_phase("soar").unwrap(), Some("apply"));
    }

    #[test]
    fn steps_back_and_continues_the_same_way() {
        let (a, _) = adapter(4);
        a.execute("soar", "run -d 5").unwrap();
        let first = walk(&a, 12);
        assert_eq!(a.decision_count("soar").unwrap(), 17);
        assert!(a.snapshots("soar").unwrap().contains(&8));
        // Back to 5 (a replay from the snapshot at 4), then forward again.
        assert_eq!(a.restore("soar", 5).unwrap(), 5);
        assert_eq!(a.decision_count("soar").unwrap(), 5);
        assert!(a.snapshots("soar").unwrap().iter().all(|d| *d <= 5));
        let again = walk(&a, 12);
        assert_eq!(first, again);
        // One step back.
        a.restore("soar", 16).unwrap();
        assert_eq!(walk(&a, 1), first[11..12]);
    }

    #[test]
    fn restore_refuses_the_future_and_follows_commands() {
        let (a, _) = adapter(100);
        a.execute("soar", "run -d 2").unwrap();
        assert!(a.restore("soar", 9).is_err());
        // A command between runs is part of the restored past.
        a.execute("soar", "sp {mark (state <s> ^count) --> (<s> ^marked yes)}")
            .unwrap();
        a.execute("soar", "run -d 3").unwrap();
        a.restore("soar", 3).unwrap();
        let text = a.execute("soar", "print s1").unwrap().text;
        assert!(text.contains("^marked yes"), "{text}");
        // init-soar forgets the snapshots.
        a.execute("soar", "init-soar").unwrap();
        assert!(a.snapshots("soar").unwrap().is_empty());
        assert!(a.restore("soar", 0).is_err());
    }

    #[test]
    fn stop_ends_an_unbounded_run() {
        let (a, _) = adapter(1000);
        let a = Arc::new(a);
        let runner = {
            let a = a.clone();
            std::thread::spawn(move || a.execute("soar", "run").unwrap())
        };
        std::thread::sleep(Duration::from_millis(200));
        a.stop("soar").unwrap();
        runner.join().unwrap();
        assert!(a.decision_count("soar").unwrap() > 0);
        // Snapshots were taken on the way, and stepping back still works.
        let d = a.decision_count("soar").unwrap();
        a.restore("soar", d - 1).unwrap();
        assert_eq!(a.decision_count("soar").unwrap(), d - 1);
    }

    #[test]
    fn a_stop_does_not_stop_the_next_run() {
        let (a, _) = adapter(1000);
        let a = Arc::new(a);
        let runner = {
            let a = a.clone();
            std::thread::spawn(move || a.execute("soar", "run").unwrap())
        };
        std::thread::sleep(Duration::from_millis(100));
        a.stop("soar").unwrap();
        runner.join().unwrap();
        let d = a.decision_count("soar").unwrap();
        a.execute("soar", "run -d 3").unwrap();
        assert!(a.decision_count("soar").unwrap() >= d + 2);
    }

    #[test]
    fn fast_execution_sends_no_trace_and_takes_no_snapshots() {
        let (a, events) = adapter(1);
        a.execute("soar", "run -d 2").unwrap();
        let before = a.snapshots("soar").unwrap().len();
        a.set_fast(true).unwrap();
        a.execute("soar", "write |hello| (crlf)").unwrap();
        events.lock().unwrap().clear();
        a.execute("soar", "sp {say (state <s> ^count <c>) --> (write |count | <c> (crlf))}")
            .unwrap();
        a.execute("soar", "run -d 50").unwrap();
        // One snapshot where the run started, none on the way.
        assert!(a.snapshots("soar").unwrap().len() <= before + 1);
        let items: Vec<TraceItem> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                KernelEvent::Trace { items, .. } => Some(items.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        // Only the agent's own printing comes through.
        assert!(!items.is_empty());
        assert!(items.iter().all(|i| i.kind() == TraceKind::Print), "{items:?}");
        assert_eq!(a.decision_count("soar").unwrap(), 52);
        a.set_fast(false).unwrap();
        events.lock().unwrap().clear();
        a.execute("soar", "run -d 1").unwrap();
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, KernelEvent::Trace { items, .. } if items.iter().any(|i| i.kind() == TraceKind::Decision)))
        );
    }

    #[test]
    fn thins_old_snapshots() {
        let mut s = Snapshots {
            list: Vec::new(),
            policy: SnapshotPolicy { every: 1, keep: 8 },
            dirty: false,
        };
        let mut a = Agent::new();
        for d in 0..40 {
            a.dec_phases = d;
            s.take(&a);
        }
        let kept: Vec<u64> = s.list.iter().map(|(d, _)| *d).collect();
        assert!(kept.len() <= 8, "{kept:?}");
        assert_eq!(kept[0], 0);
        assert_eq!(*kept.last().unwrap(), 39);
    }
}
