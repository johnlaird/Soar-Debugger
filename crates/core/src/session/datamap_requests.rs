//! Datamap requests: working memory checked against the Visual Soar
//! project's datamap as the agent runs, and coverage.
//!
//! | Request | Does |
//! | --- | --- |
//! | `soar/datamap` `{threadId, coverage?}` | the loaded project, the issues found so far, and with `coverage` what was never created, created but never tested, tested but never created, and enumerated values never seen |
//! | `soar/loadDatamap` `{threadId?, path?}` | loads a project (`.vsa.json` or `.vsa`); without a path, the one beside the files sourced so far |
//! | `soar/unloadDatamap` | stops checking |
//! | `soar/clearDatamapFindings` `{threadId}` | forgets the issues and coverage found so far |
//!
//! A project is also loaded by itself the first time a file inside one is
//! sourced. Checking needs the WME and preference trace, which the core then
//! keeps on in the kernel (not in the visible trace); it is off during Fast
//! Execution.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::datamap::{self, Checker, Datamap};
use crate::protocol::Request;
use crate::rules;

impl Session {
    /// Handles the datamap requests; `None` for any other command.
    pub(super) fn datamap_request(&self, req: &Request) -> Option<Outcome> {
        Some(match req.command.as_str() {
            "soar/datamap" => self.datamap_report(req),
            "soar/loadDatamap" => self.load_datamap_request(req),
            "soar/unloadDatamap" => {
                {
                    let mut state = self.shared.state.lock().unwrap();
                    state.datamap = None;
                    for t in &mut state.threads {
                        t.datamap = None;
                    }
                }
                self.shared.apply_trace_settings();
                Ok(Value::Null)
            }
            "soar/clearDatamapFindings" => (|| {
                let (id, _) = self.agent_arg(req)?;
                let mut state = self.shared.state.lock().unwrap();
                if let Some(check) = state.thread(id).and_then(|t| t.datamap.as_mut()) {
                    check.clear_findings();
                }
                Ok(Value::Null)
            })(),
            _ => return None,
        })
    }

    fn load_datamap_request(&self, req: &Request) -> Outcome {
        let path = match req.arguments.get("path").and_then(Value::as_str) {
            Some(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
            _ => self.suggested_project().ok_or(
                "no Visual Soar project was found beside the files sourced so far; choose one",
            )?,
        };
        self.load_datamap(&path)?;
        self.datamap_report(req)
    }

    /// The project beside the latest file sourced that has one.
    fn suggested_project(&self) -> Option<PathBuf> {
        let sourced = self.shared.state.lock().unwrap().sourced.clone();
        sourced.iter().rev().find_map(|f| datamap::find_project(f))
    }

    /// Loads the project of a file just sourced, if it is in one.
    pub(super) fn auto_load_datamap(&self, file: &Path) {
        if let Some(project) = datamap::find_project(file)
            && let Err(e) = self.load_datamap(&project)
        {
            self.shared.send_event(
                "output",
                json!({ "category": "stderr", "output": format!("Datamap not loaded: {e}\n") }),
            );
        }
    }

    fn load_datamap(&self, path: &Path) -> Result<(), String> {
        let mut dm = Datamap::load(path)?;
        // Rules sourced from outside the project too (such as the default
        // rules), to tell which rule made a WME.
        let sourced = self.shared.state.lock().unwrap().sourced.clone();
        let mut others: Vec<PathBuf> = rules::rules_in_sources(&sourced)
            .into_values()
            .map(PathBuf::from)
            .collect();
        others.sort();
        others.dedup();
        dm.read_actions(&others);
        let tested = dm.tested();
        let agents: Vec<String> = {
            let mut state = self.shared.state.lock().unwrap();
            state.datamap = Some((Arc::new(dm), Arc::new(tested)));
            for t in &mut state.threads {
                t.datamap = Some(Checker::new());
            }
            state.threads.iter().map(|t| t.name.clone()).collect()
        };
        self.shared.apply_trace_settings();
        let running = self.shared.state.lock().unwrap().running;
        if !running {
            for agent in agents {
                let _ = self.shared.refresh_state(&agent);
            }
        }
        Ok(())
    }

    fn datamap_report(&self, req: &Request) -> Outcome {
        let suggestion = self.suggested_project();
        let thread = self.agent_arg(req).ok().map(|(id, _)| id);
        let want_coverage = req
            .arguments
            .get("coverage")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut state = self.shared.state.lock().unwrap();
        let fast = state.fast;
        let Some((dm, tested)) = state.datamap.clone() else {
            return Ok(json!({
                "loaded": false,
                "suggestion": suggestion.map(|p| p.to_string_lossy().into_owned()),
            }));
        };
        let check = thread
            .and_then(|id| state.thread(id))
            .and_then(|t| t.datamap.as_ref());
        let mut body = json!({
            "loaded": true,
            "project": dm.project.to_string_lossy(),
            "suggestion": suggestion.map(|p| p.to_string_lossy().into_owned()),
            "vertices": dm.vertices.len(),
            "substates": dm.substates.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
            "rules": tested.rules,
            "files": tested.files,
            "missingFiles": tested.missing_files,
            "fast": fast,
        });
        if let Some(check) = check {
            body["issues"] = json!(check.issues());
            body["checked"] = json!(check.checked);
            body["unmapped"] = json!(check.unmapped);
            if want_coverage {
                body["coverage"] = json!(datamap::coverage(&dm, check, &tested));
            }
        }
        Ok(body)
    }
}
