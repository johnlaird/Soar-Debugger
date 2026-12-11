//! Time requests (stage 4): the decision history, looking back, and
//! conditional breakpoints.
//!
//! | Request | Does |
//! | --- | --- |
//! | `soar/history` `{threadId, from?, to?}` | the timeline: per-decision operators and impasses by depth, firing and change counts, output commands, errors and breakpoint hits; the goal stack entering the window; gaps where the recording disagreed with the kernel |
//! | `soar/state` `{threadId, decision}` | working memory and the goal stack as they were at the end of an earlier decision, with that decision's changes marked |
//! | `soar/state` `{threadId, marks: "decision"}` | working memory now, marking the changes of the latest decision rather than those since the previous stop |
//! | `soar/taskPanel` `{threadId, decision}` | the task panel at an earlier decision |
//! | `soar/setRecording` `{recording?, directory?}` | turns recording on or off, or moves new history files |
//! | `soar/setBreakpoints` `{breakpoints}` | replaces the conditional breakpoints (see [`crate::breakpoints`]) |
//! | `soar/breakpoints` | the breakpoints with their hit counts |
//! | `soar/rerunTo` `{threadId, decision}` | `init-soar`, then runs to the decision (exact only for a deterministic environment) |

use serde_json::{Value, json};

use super::{AgentThread, Outcome, Session};
use crate::adapter::{RunRequest, RunUnit};
use crate::breakpoints::Breakpoint;
use crate::protocol::Request;
use crate::state::{self, Snapshot, WmView};

/// The most decisions one `soar/history` request returns.
const MAX_DECISIONS: u64 = 5_000;
/// Decisions returned when no window is asked for (the latest).
const DEFAULT_WINDOW: u64 = 2_000;

/// Working memory `snapshot`, marking the changes of its latest recorded
/// decision.
pub(super) fn view_with_decision_marks(thread: &mut AgentThread, snapshot: Snapshot) -> Outcome {
    let d = thread.history.current();
    let (added, removed) = thread.history.changes_in(d)?;
    let view = WmView {
        decision: snapshot.decision,
        since: Some(d.saturating_sub(1)),
        stack: snapshot.stack,
        wmes: snapshot.wmes,
        added,
        removed,
    };
    serde_json::to_value(view).map_err(|e| e.to_string())
}

impl Session {
    /// Handles the time requests; `None` for any other command.
    pub(super) fn history_request(&self, req: &Request) -> Option<Outcome> {
        Some(match req.command.as_str() {
            "soar/history" => self.history(req),
            "soar/setRecording" => self.set_recording(req),
            "soar/setBreakpoints" => self.set_breakpoints(req),
            "soar/breakpoints" => {
                let state = self.shared.state.lock().unwrap();
                Ok(json!({ "breakpoints": state.breakpoints.list() }))
            }
            "soar/rerunTo" => self.rerun_to(req),
            _ => return None,
        })
    }

    fn history(&self, req: &Request) -> Outcome {
        let (id, _) = self.agent_arg(req)?;
        let args = &req.arguments;
        let mut state = self.shared.state.lock().unwrap();
        let recording = state.recording();
        let thread = state.thread(id).ok_or("no such thread")?;
        let h = &thread.history;
        let (first, last) = h.range().unwrap_or((0, 0));
        let to = args
            .get("to")
            .and_then(Value::as_u64)
            .unwrap_or(last)
            .min(last);
        let from = args
            .get("from")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| to.saturating_sub(DEFAULT_WINDOW - 1))
            .max(first)
            .max(to.saturating_sub(MAX_DECISIONS - 1));
        let records = if h.range().is_some() {
            h.records(from, to)
        } else {
            &[]
        };
        Ok(json!({
            "recording": recording,
            "path": h.path(),
            "size": h.size(),
            "error": h.error(),
            "current": h.current(),
            "first": first,
            "last": last,
            "from": from,
            "to": to,
            "gaps": h.gaps(),
            "stackAtStart": h.stack_at(from.saturating_sub(1)),
            "records": records,
            "userTrace": thread.user_trace,
        }))
    }

    /// Working memory and the goal stack at the end of decision `d`.
    pub(super) fn state_at(&self, id: i64, d: u64) -> Outcome {
        let mut state = self.shared.state.lock().unwrap();
        let thread = state.thread(id).ok_or("no such thread")?;
        let snapshot = thread.history.snapshot_at(d)?;
        let (added, removed) = thread.history.changes_in(d)?;
        let view = WmView {
            decision: d,
            since: Some(d.saturating_sub(1)),
            stack: snapshot.stack,
            wmes: snapshot.wmes,
            added,
            removed,
        };
        let mut body = serde_json::to_value(view).map_err(|e| e.to_string())?;
        body["lookingBack"] = json!(true);
        Ok(body)
    }

    pub(super) fn task_panel_at(&self, id: i64, d: u64) -> Outcome {
        let mut state = self.shared.state.lock().unwrap();
        let config = state.task_panel.clone();
        let thread = state.thread(id).ok_or("no such thread")?;
        let snap = thread.history.snapshot_at(d)?;
        Ok(json!({ "sections": state::task_panel(&config, &snap.wmes, &snap.stack) }))
    }

    fn set_recording(&self, req: &Request) -> Outcome {
        let args = &req.arguments;
        let turned_on = {
            let mut state = self.shared.state.lock().unwrap();
            if let Some(dir) = args.get("directory").and_then(Value::as_str) {
                state.history_dir = dir.into();
            }
            match args.get("recording").and_then(Value::as_bool) {
                Some(on) => {
                    let was = state.recording();
                    state.not_recording = !on;
                    on && !was
                }
                None => false,
            }
        };
        self.shared.apply_trace_settings();
        if turned_on {
            let agents: Vec<String> = {
                let state = self.shared.state.lock().unwrap();
                state.threads.iter().map(|t| t.name.clone()).collect()
            };
            for agent in agents {
                let _ = self.shared.refresh_state(&agent);
            }
        }
        let state = self.shared.state.lock().unwrap();
        Ok(json!({
            "recording": state.recording(),
            "directory": state.history_dir(),
        }))
    }

    fn set_breakpoints(&self, req: &Request) -> Outcome {
        let list: Vec<Breakpoint> = serde_json::from_value(
            req.arguments
                .get("breakpoints")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        )
        .map_err(|e| format!("bad breakpoint: {e}"))?;
        let body = {
            let mut state = self.shared.state.lock().unwrap();
            state.breakpoints.set(list)?;
            json!({ "breakpoints": state.breakpoints.list() })
        };
        self.shared.apply_trace_settings();
        Ok(body)
    }

    fn rerun_to(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let d = req
            .arguments
            .get("decision")
            .and_then(Value::as_u64)
            .ok_or("soar/rerunTo needs a decision")?;
        let out = self
            .run_command(&agent, "init-soar", true)
            .map_err(|e| e.to_string())?;
        if out.is_error {
            return Err(out.text);
        }
        if d > 0 {
            self.start_run(req, RunRequest::new(RunUnit::Decision, d), "step")?;
        }
        Ok(json!({ "decision": d }))
    }
}
