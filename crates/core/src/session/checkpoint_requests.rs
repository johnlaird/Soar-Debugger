//! Checkpoints: saving an agent to a file and restoring it in a later run;
//! see [`crate::checkpoint`] for what a checkpoint holds and when a restore
//! is exact.
//!
//! | Request | Does |
//! | --- | --- |
//! | `soar/saveCheckpoint` `{threadId, path}` | writes the agent's checkpoint; answers `{path, decision, steps, warnings}` |
//! | `soar/checkpointInfo` `{path}` | what a checkpoint file holds: kernel, agent, decision, when saved, changed files |
//! | `launch` `{checkpoint, soarPath?}` | starts a kernel of the checkpoint's kind (CSoar from `soarPath`), replays the checkpoint silently, and stops at its decision |
//!
//! Agents in a kernel the debugger started can be checkpointed: the
//! debugger journals every command that changes such an agent, with the
//! decision and phase it was given at, and gives a CSoar agent a random
//! seed of its own choosing so that its runs can be repeated.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::adapter::{KernelAdapter, RunRequest, RunUnit};
use crate::checkpoint::{self, Checkpoint, Journal, Step};
use crate::history::{History, TraceSettings};
use crate::protocol::Request;
use crate::trace::{TraceItem, TraceKind};

/// Why an attached agent has no checkpoints.
const NOT_STARTED: &str = "Checkpoints need a kernel the debugger started (Start CSoar or Soar-Rust): \
     an attached kernel may have had input the debugger never saw.";

/// How many runs without progress mean the agent cannot go on.
const MAX_STALLS: u32 = 3;

impl Session {
    /// Handles the checkpoint requests; `None` for any other command.
    pub(super) fn checkpoint_request(&self, req: &Request) -> Option<Outcome> {
        Some(match req.command.as_str() {
            "soar/saveCheckpoint" => self.save_checkpoint(req),
            "soar/checkpointInfo" => checkpoint_info(&req.arguments),
            _ => return None,
        })
    }

    /// Starts journals for every agent of a kernel the debugger has just
    /// started.
    pub(super) fn start_journals(&self, kind: &'static str) {
        let names: Vec<String> = {
            let mut state = self.shared.state.lock().unwrap();
            state.started = Some(kind);
            state.threads.iter().map(|t| t.name.clone()).collect()
        };
        for name in names {
            self.start_journal(&name, None);
        }
    }

    /// Starts an agent's journal, if the debugger started its kernel. A
    /// CSoar agent gets `seed` (or a new random seed), so that a replay
    /// makes the same random choices; the embedded kernels start every
    /// agent from the same seed already.
    pub(super) fn start_journal(&self, agent: &str, seed: Option<u32>) {
        let Ok(adapter) = self.adapter() else { return };
        let Some(kind) = self.shared.state.lock().unwrap().started else {
            return;
        };
        let seed = match (kind, seed) {
            (_, Some(s)) => Some(s),
            ("csoar", None) => Some(checkpoint::new_seed()),
            // (an installed soar-sml seeds its generator as CSoar does)
            ("soar-rust", None) if !adapter.kernel_info().name.ends_with("(embedded)") => {
                Some(checkpoint::new_seed())
            }
            _ => None,
        };
        let seed = seed.filter(|s| {
            adapter
                .execute(agent, &format!("srand {s}"))
                .is_ok_and(|o| !o.is_error)
        });
        let cwd = adapter
            .execute(agent, "pwd")
            .ok()
            .filter(|o| !o.is_error)
            .map(|o| o.text.trim().to_owned())
            .filter(|t| !t.is_empty() && !t.contains('\n'));
        let mut state = self.shared.state.lock().unwrap();
        state.thread_by_name(agent).journal = Some(Journal {
            seed,
            cwd,
            steps: Vec::new(),
        });
    }

    /// Adds a command to the agent's journal, if it keeps one and the
    /// command changes the agent. Called before the command runs.
    pub(super) fn journal(&self, agent: &str, command: &str, adapter: &dyn KernelAdapter) {
        if !checkpoint::is_journaled(command) {
            return;
        }
        {
            let state = self.shared.state.lock().unwrap();
            let keeps = state
                .threads
                .iter()
                .any(|t| t.name == agent && t.journal.is_some());
            if !keeps || state.replaying {
                return;
            }
        }
        let decision = adapter.decision_count(agent).unwrap_or(0);
        let phase = adapter
            .current_phase(agent)
            .ok()
            .flatten()
            .map(str::to_owned);
        let mut state = self.shared.state.lock().unwrap();
        if let Some(journal) = &mut state.thread_by_name(agent).journal {
            journal.steps.push(Step {
                decision,
                phase,
                command: command.to_owned(),
            });
        }
    }

    fn save_checkpoint(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let path = req
            .arguments
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.trim().is_empty())
            .ok_or("soar/saveCheckpoint needs a path")?;
        let adapter = self.adapter()?;
        let (kind, journal) = {
            let mut state = self.shared.state.lock().unwrap();
            if state.running {
                return Err("stop the run before saving a checkpoint".to_owned());
            }
            let kind = state.started.ok_or(NOT_STARTED)?;
            let thread = state.thread(id).ok_or("no such thread")?;
            (kind, thread.journal.clone().ok_or(NOT_STARTED)?)
        };
        let decision = adapter.decision_count(&agent).map_err(|e| e.to_string())?;
        let phase = adapter.current_phase(&agent).ok().flatten();
        let cp = Checkpoint::new(
            kind,
            &adapter.kernel_info().name,
            &agent,
            &journal,
            decision,
            phase,
        );
        cp.save(Path::new(path))?;
        Ok(json!({
            "path": path,
            "decision": decision,
            "phase": phase,
            "steps": cp.steps.len(),
            "warnings": cp.warnings,
        }))
    }

    /// `launch` with a checkpoint: starts its kind of kernel and replays it.
    pub(super) fn launch_checkpoint(&self, req: &Request) -> Outcome {
        let path = req
            .arguments
            .get("checkpoint")
            .and_then(Value::as_str)
            .ok_or("launch needs a checkpoint path")?;
        let cp = Checkpoint::load(Path::new(path))?;
        let mut launch = req.clone();
        let args = launch
            .arguments
            .as_object_mut()
            .ok_or("launch needs arguments")?;
        args.remove("checkpoint");
        args.remove("source");
        if cp.kernel == "csoar" {
            args.remove("kernel");
        } else if cp.kernel != "soar-rust" {
            return Err(format!(
                "this checkpoint was saved from {}, which the debugger no longer runs; \
                 start CSoar or Soar-Rust and run the agent again",
                cp.kernel_name
            ));
        } else {
            args.insert("kernel".into(), json!(cp.kernel));
            args.insert("agent".into(), json!(cp.agent));
        }
        let mut body = self.dispatch(&launch, &mut Vec::new())?;
        let adapter = self.adapter()?;
        if !adapter
            .agents()
            .map_err(|e| e.to_string())?
            .contains(&cp.agent)
        {
            adapter.create_agent(&cp.agent).map_err(|e| e.to_string())?;
            self.shared.state.lock().unwrap().thread_by_name(&cp.agent);
            self.start_journal(&cp.agent, cp.seed);
        }
        let mut warnings = cp.warnings.clone();
        let changed = cp.changed_files();
        if !changed.is_empty() {
            warnings.push(format!(
                "Changed since the checkpoint was saved, so the restored agent may differ: {}.",
                changed.join(", ")
            ));
        }
        let errors = self.replay(&adapter, &cp)?;
        warnings.extend(errors);
        let id = self
            .shared
            .state
            .lock()
            .unwrap()
            .thread_by_name(&cp.agent)
            .id;
        let mut marker = TraceItem::new(
            TraceKind::Message,
            format!(
                "--- Restored checkpoint {path} at decision {} ---",
                cp.decision
            ),
        );
        marker.decision = Some(cp.decision);
        let mut items = vec![marker];
        items.extend(
            warnings
                .iter()
                .map(|w| TraceItem::new(TraceKind::Error, w.clone())),
        );
        self.shared.push_trace(&cp.agent, items);
        self.shared.state.lock().unwrap().stop_reason = "entry";
        let shared = self.shared.clone();
        std::thread::Builder::new()
            .name("restore".into())
            .spawn(move || shared.report_stop())
            .map_err(|e| e.to_string())?;
        body["soar"]["checkpoint"] = json!({
            "threadId": id,
            "decision": cp.decision,
            "warnings": warnings,
        });
        // The agent restored first, as the client's current agent.
        if let Some(threads) = body["soar"]["threads"].as_array_mut() {
            threads.sort_by_key(|t| t["name"] != json!(cp.agent));
            if !threads.iter().any(|t| t["name"] == json!(cp.agent)) {
                threads.insert(0, json!({ "id": id, "name": cp.agent }));
            }
        }
        Ok(body)
    }

    /// Replays a checkpoint into its (fresh) agent, silently. Answers the
    /// errors that commands reported on the way, which a replay passes over
    /// as the original run did.
    fn replay(
        &self,
        adapter: &Arc<dyn KernelAdapter>,
        cp: &Checkpoint,
    ) -> Result<Vec<String>, String> {
        let agent = cp.agent.as_str();
        self.shared.state.lock().unwrap().replaying = true;
        let result = (|| {
            let mut errors = Vec::new();
            if let Some(dir) = &cp.cwd {
                // Forward slashes, which Windows accepts and Soar does not read as escapes.
                let dir = dir.replace('\\', "/");
                let _ = adapter.execute(agent, &format!("cd {}", super::quote(&dir)));
            }
            if let Some(seed) = cp.seed {
                let _ = adapter.execute(agent, &format!("srand {seed}"));
            }
            for step in &cp.steps {
                advance(&**adapter, agent, step.decision, step.phase.as_deref())?;
                match adapter.execute(agent, &step.command) {
                    Ok(out) if out.is_error => {
                        errors.push(format!("Replaying `{}`: {}", step.command, out.text.trim()))
                    }
                    Ok(_) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            advance(&**adapter, agent, cp.decision, cp.phase.as_deref())?;
            Ok(errors)
        })();
        {
            let mut state = self.shared.state.lock().unwrap();
            state.replaying = false;
            let dir = state.history_dir();
            let thread = state.thread_by_name(agent);
            thread.journal = Some(cp.journal());
            thread.history = History::new(&dir, agent);
            thread.snapshot = None;
            thread.previous = None;
            thread.last_run = None;
            thread.rl_series.clear();
            thread.wm_dirty = false;
        }
        // The user's trace settings, and the history's first keyframe.
        self.shared.start_recording(agent);
        result
    }
}

/// Runs the agent, with its trace off, until it reaches `decision` with
/// `phase` next (any phase if either is unknown).
fn advance(
    adapter: &dyn KernelAdapter,
    agent: &str,
    decision: u64,
    phase: Option<&str>,
) -> Result<(), String> {
    let at = || -> Result<(u64, Option<&'static str>), String> {
        Ok((
            adapter.decision_count(agent).map_err(|e| e.to_string())?,
            adapter.current_phase(agent).ok().flatten(),
        ))
    };
    let mut now = at()?;
    let reached = |(d, p): (u64, Option<&str>)| {
        d == decision && (phase.is_none() || p.is_none() || p == phase)
    };
    if reached(now) {
        return Ok(());
    }
    // The agent's own files may have set the trace: quiet it for the run
    // and put it back after.
    let user = adapter
        .execute(agent, "trace")
        .ok()
        .and_then(|o| TraceSettings::parse(&o.text));
    let _ = adapter.execute(agent, &TraceSettings::default().command());
    let mut stalls = 0;
    let result = loop {
        if reached(now) {
            break Ok(());
        }
        if now.0 > decision {
            break Err(format!(
                "The replay went past decision {decision} (to {}): the run did not repeat. \
                 Restoring is exact only if the agent's files are unchanged and nothing outside \
                 the debugger gave it input.",
                now.0
            ));
        }
        let run = if now.0 + 1 < decision {
            RunRequest::new(RunUnit::Decision, decision - 1 - now.0)
        } else {
            RunRequest::new(RunUnit::Phase, 1)
        };
        if let Err(e) = adapter.run(agent, run) {
            break Err(e.to_string());
        }
        let next = at()?;
        if next == now {
            stalls += 1;
            if stalls >= MAX_STALLS {
                break Err(format!(
                    "The agent stopped at decision {} (halted?) before reaching decision {decision}.",
                    now.0
                ));
            }
        } else {
            stalls = 0;
        }
        now = next;
    };
    if let Some(user) = user {
        let _ = adapter.execute(agent, &user.command());
    }
    result
}

/// What a checkpoint file holds.
fn checkpoint_info(args: &Value) -> Outcome {
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or("soar/checkpointInfo needs a path")?;
    let cp = Checkpoint::load(Path::new(path))?;
    Ok(json!({
        "kernel": cp.kernel,
        "kernelName": cp.kernel_name,
        "agent": cp.agent,
        "decision": cp.decision,
        "phase": cp.phase,
        "saved": cp.saved,
        "steps": cp.steps.len(),
        "changedFiles": cp.changed_files(),
        "warnings": cp.warnings,
    }))
}
