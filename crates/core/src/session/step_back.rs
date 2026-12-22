//! Stepping back (stage 6): embedded Soar-Rust, and the requests that put
//! the agent back at an earlier decision.
//!
//! | Request | Does |
//! | --- | --- |
//! | `launch` `{kernel: "soar-rust", soarRustPath?, builtIn?, agent?, source?, snapshotEvery?, snapshotsKept?}` | starts the newest installed Soar-Rust (`soar-sml`, or the one at `soarRustPath`) and attaches to it; with `builtIn`, or when none is installed, runs the copy built into the debugger; then sources the files |
//! | `stepBack` `{threadId}` | back one decision |
//! | `soar/backTarget` `{threadId}` | where `reverseContinue` would go: `{decision, breakpoint, now}` |
//! | `reverseContinue` `{threadId}` | back to the latest earlier decision where a breakpoint was hit, or to the earliest one that can be restored |
//! | `soar/restoreTo` `{threadId, decision}` | back to the end of `decision` |
//! | `soar/snapshots` `{threadId}` | the decisions with snapshots, and the earliest that can be restored |
//!
//! After a restore the agent is exactly as it was at the end of that
//! decision, so running on continues from there. The decision history is
//! cut back to the same decision (what came after is dropped from the
//! timeline; the trace keeps it, below a marker line), and a `stopped`
//! event follows as after any step.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Outcome, Session, Shared};
use crate::history::History;
use crate::protocol::Request;
use crate::trace::{TraceItem, TraceKind};

impl Session {
    /// Handles the step-back requests; `None` for any other command.
    pub(super) fn step_back_request(&self, req: &Request) -> Option<Outcome> {
        Some(match req.command.as_str() {
            "stepBack" => self.step_back(req),
            "reverseContinue" => self.reverse_continue(req),
            "soar/backTarget" => self
                .back_target(req)
                .map(|(d, hit, now)| json!({ "decision": d, "breakpoint": hit, "now": now })),
            "soar/restoreTo" => {
                let Some(d) = req.arguments.get("decision").and_then(Value::as_u64) else {
                    return Some(Err("soar/restoreTo needs a decision".to_owned()));
                };
                self.restore_to(req, d, "goto")
            }
            "soar/snapshots" => self.snapshot_list(req),
            _ => return None,
        })
    }

    /// `launch` `{kernel: "soar-rust"}`: the newest installed `soar-sml`
    /// over SML (so a new Soar-Rust release needs no new debugger), or the
    /// built-in copy when asked for (`builtIn`) or when none is found. Over
    /// SML, stepping back needs Soar-Rust 0.0.7 or later, which keeps the
    /// snapshots in the kernel.
    pub(super) fn launch_soar_rust(&self, req: &Request) -> Outcome {
        let args = &req.arguments;
        // (the unit tests use the built-in copy unless they ask otherwise, so
        // that a soar-sml installed where they run does not change them)
        let built_in = args
            .get("builtIn")
            .and_then(Value::as_bool)
            .unwrap_or(cfg!(test));
        let hint = args.get("soarRustPath").and_then(Value::as_str);
        if !built_in {
            if let Some(found) = crate::launch::find_soar_sml(hint) {
                return self.launch_soar_sml(req, &found.program);
            }
            if hint.is_some_and(|h| !h.trim().is_empty()) {
                return Err(format!(
                    "no soar-sml program at {}",
                    hint.unwrap_or_default()
                ));
            }
        }
        self.launch_embedded(req)
    }

    /// Starts an installed `soar-sml` with the request's agent and attaches.
    fn launch_soar_sml(&self, req: &Request, program: &std::path::Path) -> Outcome {
        use crate::launch::LaunchedKernel;
        use crate::sml::SmlAdapter;
        let args = &req.arguments;
        let agent = args.get("agent").and_then(Value::as_str).unwrap_or("soar");
        let launched = LaunchedKernel::start_soar_sml(program, agent).map_err(|e| e.to_string())?;
        let mut tries = 0;
        let adapter = loop {
            match SmlAdapter::connect("127.0.0.1", launched.port) {
                Ok(a) => break a,
                Err(e) if tries >= 5 => return Err(e.to_string()),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        };
        adapter.own_host();
        let mut policy = crate::embedded::SnapshotPolicy::default();
        if let Some(n) = args.get("snapshotEvery").and_then(Value::as_u64) {
            policy.every = n.max(1);
        }
        if let Some(n) = args.get("snapshotsKept").and_then(Value::as_u64) {
            policy.keep = usize::try_from(n).unwrap_or(usize::MAX).max(2);
        }
        adapter.snapshot_policy(policy.every, policy.keep);
        let mut body = self
            .install(Arc::new(adapter), Some(launched))
            .map_err(|e| e.to_string())?;
        self.start_journals("soar-rust");
        body["soar"]["checkpoints"] = json!(true);
        body["soar"]["program"] = json!(program.display().to_string());
        self.source_files(req)?;
        Ok(body)
    }

    /// Starts the embedded kernel, Soar-Rust (`kernel: "soar-rust"`).
    #[cfg(feature = "soar-rust")]
    pub(super) fn launch_embedded(&self, req: &Request) -> Outcome {
        use crate::adapter::KernelAdapter;
        use crate::embedded::SnapshotPolicy;
        let args = &req.arguments;
        let mut policy = SnapshotPolicy::default();
        if let Some(n) = args.get("snapshotEvery").and_then(Value::as_u64) {
            policy.every = n.max(1);
        }
        if let Some(n) = args.get("snapshotsKept").and_then(Value::as_u64) {
            policy.keep = usize::try_from(n).unwrap_or(usize::MAX).max(2);
        }
        let agent = args.get("agent").and_then(Value::as_str).unwrap_or("soar");
        let adapter: Arc<dyn KernelAdapter> = match args.get("kernel").and_then(Value::as_str) {
            #[cfg(feature = "soar-rust")]
            Some("soar-rust") => Arc::new(
                crate::embedded::rust::EmbeddedAdapter::start(agent, policy)
                    .map_err(|e| e.to_string())?,
            ),
            Some(k) => return Err(format!("this build of the debugger does not include {k}")),
            None => return Err("launch needs a kernel".to_owned()),
        };
        let mut body = self.install(adapter, None).map_err(|e| e.to_string())?;
        self.start_journals("soar-rust");
        body["soar"]["checkpoints"] = json!(true);
        self.source_files(req)?;
        Ok(body)
    }

    #[cfg(not(feature = "soar-rust"))]
    pub(super) fn launch_embedded(&self, req: &Request) -> Outcome {
        let kernel = req
            .arguments
            .get("kernel")
            .and_then(Value::as_str)
            .unwrap_or("it");
        Err(format!(
            "this build of the debugger does not include {kernel}"
        ))
    }

    /// Sources the launch request's `source` files into its agent.
    pub(super) fn source_files(&self, req: &Request) -> Result<(), String> {
        let sources: Vec<String> = match req.arguments.get("source") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        if let Ok((_, agent)) = self.agent_arg(req) {
            for file in sources {
                self.run_command(&agent, &format!("source {}", super::quote(&file)), true)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn step_back(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let now = self
            .adapter()?
            .decision_count(&agent)
            .map_err(|e| e.to_string())?;
        if now == 0 {
            return Err("the agent is at its first decision".to_owned());
        }
        self.restore_to(req, now - 1, "step")
    }

    /// Where `reverseContinue` would go: the decision, whether a breakpoint
    /// was hit there (otherwise it is the earliest one that can be
    /// restored), and the decision the agent is at now.
    fn back_target(&self, req: &Request) -> Result<(u64, bool, u64), String> {
        let (id, agent) = self.agent_arg(req)?;
        let adapter = self.adapter()?;
        let now = adapter.decision_count(&agent).map_err(|e| e.to_string())?;
        let earliest = adapter
            .snapshots(&agent)
            .map_err(|e| e.to_string())?
            .first()
            .copied()
            .ok_or("there is nothing to go back to")?;
        // The latest earlier decision with a breakpoint hit: stop at its end,
        // as a forward run would have.
        let mut state = self.shared.state.lock().unwrap();
        let thread = state.thread(id).ok_or("no such thread")?;
        let to = now.saturating_sub(1);
        let hit = thread
            .history
            .records(earliest, to)
            .iter()
            .rev()
            .find(|r| !r.hits.is_empty())
            .map(|r| r.decision);
        Ok((hit.unwrap_or(earliest), hit.is_some(), now))
    }

    fn reverse_continue(&self, req: &Request) -> Outcome {
        let (d, hit, _) = self.back_target(req)?;
        self.restore_to(req, d, if hit { "breakpoint" } else { "goto" })
    }

    /// Puts the agent back at the end of decision `d` and reports the stop.
    fn restore_to(&self, req: &Request, d: u64, reason: &'static str) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let adapter = self.adapter()?;
        if self.shared.state.lock().unwrap().running {
            return Err("pause the run before stepping back".to_owned());
        }
        let reached = adapter.restore(&agent, d).map_err(|e| e.to_string())?;
        {
            let mut state = self.shared.state.lock().unwrap();
            let dir = state.history_dir();
            state.stop_reason = reason;
            let thread = state.thread(id).ok_or("no such thread")?;
            if thread.history.rewind(reached).is_err() {
                // Not recorded that far back: start the history afresh.
                thread.history = History::new(&dir, &agent);
            }
            thread.snapshot = None;
            thread.previous = None;
            thread.last_run = None;
            thread.rl_series.retain(|s| s.decision <= reached);
            thread.trace.abandon_after(reached);
            if let Some(journal) = &mut thread.journal {
                journal.rewind(reached);
            }
        }
        let mut marker = TraceItem::new(
            TraceKind::Message,
            format!("--- Stepped back to decision {reached} ---"),
        );
        marker.decision = Some(reached);
        self.shared.push_trace(&agent, vec![marker]);
        let shared: Arc<Shared> = self.shared.clone();
        std::thread::Builder::new()
            .name("restore".into())
            .spawn(move || shared.report_stop())
            .map_err(|e| e.to_string())?;
        Ok(json!({ "decision": reached }))
    }

    fn snapshot_list(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let adapter = self.adapter()?;
        let snapshots = adapter.snapshots(&agent).map_err(|e| e.to_string())?;
        Ok(json!({
            "supportsStepBack": adapter.kernel_info().supports_step_back,
            "earliest": snapshots.first(),
            "snapshots": snapshots,
        }))
    }
}
