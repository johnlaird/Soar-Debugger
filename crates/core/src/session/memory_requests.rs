//! Memory, learning and statistics requests (stage 5).
//!
//! | Request | Does |
//! | --- | --- |
//! | `soar/modules` `{threadId}` | which of semantic memory, episodic memory, RL and chunking the kernel has, and whether each is on |
//! | `soar/setModule` `{threadId, module, enabled}` | turns `smem`, `epmem`, `rl` or `chunking` on or off |
//! | `soar/smem` `{threadId, lti?, query?, max?}` | LTIs: all (`print @`), one with its neighbours, or those a cue retrieves; with the agents' `^smem` links now |
//! | `soar/epmem` `{threadId, episode?}` | an episode's structure, the number of episodes, and the agents' `^epmem` cues and results now |
//! | `soar/rl` `{threadId}` | each RL rule's value and update count, and values sampled at each stop since (sampling starts with this request) |
//! | `soar/chunks` `{threadId}` | chunks learned, those the explainer recorded, and whether it records all |
//! | `soar/explain` `{threadId, name}` | a chunk's text and its explanation: the chunk with identities, formation, constraints, identity analysis and statistics |
//! | `soar/setExplainAll` `{threadId, enabled}` | has the explainer record every chunk (`explain all on`) |
//! | `soar/stats` `{threadId}` | `stats` numbers, firings per rule, the last run's outcome, samples at stops (`series`) and, where the kernel counts them (Soar-Rust), each decision's live rete tokens (`tokens`, `[decision, count]` pairs, thinned to at most 2,000) |
//! | `soar/saveRunSummary` `{threadId, label?, directory?}` | saves the run summary as JSON; returns it and its path |
//! | `soar/runSummaries` `{directory?, agent?}` | saved summaries, oldest first, for comparing runs |

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::{Outcome, PerfSample, RlSample, Session, Shared, TokenTrack};
use crate::adapter::KernelAdapter;
use crate::memories::{
    self, Node, RunSummary, parse_cycle_tokens, parse_explained, parse_nodes, parse_rl,
    parse_stats, parse_table, parse_token_bytes, table_value,
};
use crate::protocol::Request;
use crate::rules::parse_firing_counts;
use crate::state::Wme;

/// Semantic memory statistics shown beside the summary's nodes and edges.
const SMEM_STATS: &[(&str, &str)] = &[
    ("queries", "Queries"),
    ("retrieves", "Retrieves"),
    ("stores", "Stores"),
];
/// Episodic memory statistics shown, with their labels.
const EPMEM_STATS: &[(&str, &str)] = &[
    ("time", "Time"),
    ("queries", "Queries"),
    ("retrievals", "Retrievals"),
];

/// The most LTIs `soar/smem` returns.
const MAX_LTIS: usize = 2_000;
/// The most RL samples kept per agent.
pub(super) const MAX_RL_SAMPLES: usize = 5_000;
/// The most per-decision token counts kept per agent.
const MAX_TOKEN_POINTS: usize = 1_000_000;
/// The most token points `soar/stats` returns (thinned, keeping peaks).
const TOKEN_PLOT_POINTS: usize = 2_000;
/// Rules listed in a run summary.
const TOP_RULES: usize = 25;
/// The most summaries `soar/runSummaries` returns (the latest).
const MAX_SUMMARIES: usize = 500;

impl Session {
    /// Handles the memory requests; `None` for any other command.
    pub(super) fn memory_request(&self, req: &Request) -> Option<Outcome> {
        Some(match req.command.as_str() {
            "soar/modules" => self.modules(req),
            "soar/setModule" => self.set_module(req),
            "soar/smem" => self.smem(req),
            "soar/epmem" => self.epmem(req),
            "soar/rl" => self.rl(req),
            "soar/chunks" => self.chunks(req),
            "soar/explain" => self.explain(req),
            "soar/setExplainAll" => self.set_explain_all(req),
            "soar/stats" => self.stats(req),
            "soar/saveRunSummary" => self.save_run_summary(req),
            "soar/runSummaries" => run_summaries(&req.arguments),
            _ => return None,
        })
    }

    /// A command's text, or `None` if the kernel does not know it.
    fn try_command(&self, agent: &str, command: &str) -> Result<Option<String>, String> {
        let out = self
            .adapter()?
            .execute(agent, command)
            .map_err(|e| e.to_string())?;
        Ok((!out.is_error && !unsupported(&out.text)).then_some(out.text))
    }

    /// Whether the agent has run a decision. Before that, semantic and
    /// episodic memory may not have opened their databases, and a command
    /// that opens one from the debugger's connection (`smem --stats`,
    /// `print @`, `smem --query`, `epmem --stats`, `epmem --print`) can crash
    /// a Soar 9.6.5 kernel (seen on GitHub's Ubuntu 24.04 runners).
    fn has_run(&self, agent: &str) -> Result<bool, String> {
        Ok(self
            .adapter()?
            .decision_count(agent)
            .map_err(|e| e.to_string())?
            > 0)
    }

    fn modules(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let has_run = self.has_run(&agent)?;
        // Each module is probed: Soar-Rust answers a
        // command for a module it was built without with a warning that
        // it "is not supported" (see `unsupported`).
        let try_module = |command: &str| self.try_command(&agent, command);
        let smem = match self.try_command(&agent, "smem")? {
            Some(text) => {
                let rows = parse_table(&text);
                let enabled = table_value(&rows, "Enabled") == Some("on");
                let mut stats: Vec<(String, String)> = ["Nodes", "Edges"]
                    .iter()
                    .filter_map(|l| table_value(&rows, l).map(|v| ((*l).to_owned(), v.to_owned())))
                    .collect();
                if enabled && has_run {
                    stats.extend(self.module_stats(&agent, "smem", SMEM_STATS)?);
                }
                json!({ "available": true, "enabled": enabled, "summary": rows, "stats": stats })
            }
            None => json!({ "available": false }),
        };
        let epmem = match try_module("epmem --get learning")? {
            Some(text) => {
                let enabled = text.trim().ends_with("on");
                let stats = if has_run {
                    self.module_stats(&agent, "epmem", EPMEM_STATS)?
                } else {
                    Vec::new()
                };
                // Time is the number the next episode will get.
                let episodes = table_value(&stats, "Time")
                    .and_then(|t| t.parse::<u64>().ok())
                    .map_or(0, |t| t.saturating_sub(1));
                json!({ "available": true, "enabled": enabled, "episodes": episodes, "stats": stats })
            }
            None => json!({ "available": false }),
        };
        let rl = match try_module("rl --get learning")? {
            Some(text) => {
                let enabled = text.trim().ends_with("on");
                // Sample values at every stop from now on, so the chart has
                // points before its own tab is opened.
                if enabled {
                    self.shared.state.lock().unwrap().rl_watch = true;
                }
                json!({ "available": true, "enabled": enabled })
            }
            None => json!({ "available": false }),
        };
        let chunking = match try_module("chunk ?")?.and(try_module("chunk")?) {
            Some(text) => {
                let rows = parse_table(&text);
                let mode = table_value(&rows, "When Soar will learn rules").unwrap_or("never");
                let explain = self.try_command(&agent, "explain all")?;
                json!({
                    "available": true,
                    "explain": explain.is_some(),
                    "enabled": mode != "never",
                    "mode": mode,
                    "learned": table_value(&rows, "Chunks learned").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
                    "explainAll": explain.is_some_and(|t| !t.contains("not currently")),
                    "summary": rows,
                })
            }
            None => json!({ "available": false }),
        };
        Ok(json!({ "smem": smem, "epmem": epmem, "rl": rl, "chunking": chunking }))
    }

    /// Statistics asked for one at a time. The whole summary (`smem --stats`,
    /// `epmem --stats`) also prints the SQLite version, which crashes some
    /// Soar 9.6.5 builds (seen on GitHub's Ubuntu 24.04 runners).
    fn module_stats(
        &self,
        agent: &str,
        module: &str,
        names: &[(&str, &str)],
    ) -> Result<Vec<(String, String)>, String> {
        let mut rows = Vec::new();
        for (stat, label) in names {
            if let Some(text) = self.try_command(agent, &format!("{module} --stats {stat}"))? {
                let value = text.trim();
                if !value.is_empty() {
                    rows.push(((*label).to_owned(), value.to_owned()));
                }
            }
        }
        Ok(rows)
    }

    fn set_module(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let args = &req.arguments;
        let on = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let command = match (args.get("module").and_then(Value::as_str), on) {
            (Some("smem"), true) => "smem --enable",
            (Some("smem"), false) => "smem --disable",
            (Some("epmem"), true) => "epmem --enable",
            (Some("epmem"), false) => "epmem --disable",
            (Some("rl"), true) => "rl --set learning on",
            (Some("rl"), false) => "rl --set learning off",
            (Some("chunking"), true) => "chunk always",
            (Some("chunking"), false) => "chunk never",
            (other, _) => return Err(format!("no module {}", other.unwrap_or("given"))),
        };
        let text = self.checked(&agent, command)?;
        Ok(json!({ "command": command, "output": text.trim() }))
    }

    /// The `^smem` or `^epmem` links of every state now: for each, the
    /// WMEs under its command and result.
    fn memory_links(&self, id: i64, module: &str) -> Value {
        let mut state = self.shared.state.lock().unwrap();
        let Some(snapshot) = state.thread(id).and_then(|t| t.snapshot.as_ref()) else {
            return json!([]);
        };
        let wmes = &snapshot.wmes;
        let links: Vec<Value> = wmes
            .iter()
            .filter(|w| w.attr == module)
            .map(|link| {
                let part = |name: &str| -> Vec<&Wme> {
                    let mut out = Vec::new();
                    for w in wmes.iter().filter(|w| w.id == link.value && w.attr == name) {
                        subtree(wmes, &w.value, 4, &mut out);
                    }
                    out
                };
                json!({
                    "state": link.id,
                    "link": link.value,
                    "command": part("command"),
                    "result": part("result"),
                })
            })
            .collect();
        json!(links)
    }

    fn smem(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let args = &req.arguments;
        if !self.has_run(&agent)? {
            return Ok(json!({
                "command": "",
                "nodes": [],
                "total": 0,
                "messages": ["Semantic memory opens its database when the agent first runs: run a decision to browse it."],
                "links": self.memory_links(id, "smem"),
            }));
        }
        let max = args
            .get("max")
            .and_then(Value::as_u64)
            .map_or(MAX_LTIS, |m| (m as usize).min(MAX_LTIS));
        let (command, text) = if let Some(cue) = args.get("query").and_then(Value::as_str) {
            let cue = cue.trim();
            if cue.is_empty() || cue.contains(['{', '}']) {
                return Err("a query is one or more conditions like (<a> ^name alpha)".into());
            }
            let command = format!("smem --query {{{cue}}}");
            let text = self.checked(&agent, &command)?;
            (command, text)
        } else if let Some(lti) = args.get("lti").and_then(Value::as_str) {
            if !lti.starts_with('@') || lti.contains(char::is_whitespace) {
                return Err(format!("{lti} is not an LTI (like @12)"));
            }
            let command = format!("print {lti} --depth 2");
            let text = self.checked(&agent, &command)?;
            (command, text)
        } else {
            let command = "print @".to_owned();
            let text = self.checked(&agent, &command)?;
            (command, text)
        };
        let mut nodes: Vec<Node> = parse_nodes(&text);
        let total = nodes.len();
        nodes.truncate(max);
        let messages: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("SMem|"))
            .map(|l| l.trim_start_matches("SMem|").trim())
            .collect();
        Ok(json!({
            "command": command,
            "nodes": nodes,
            "total": total,
            "messages": messages,
            "links": self.memory_links(id, "smem"),
        }))
    }

    fn epmem(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        if !self.has_run(&agent)? {
            return Ok(json!({
                "episodes": 0,
                "episode": null,
                "nodes": null,
                "links": self.memory_links(id, "epmem"),
            }));
        }
        let episodes = self
            .try_command(&agent, "epmem --stats time")?
            .and_then(|t| {
                t.split_whitespace()
                    .last()
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .map_or(0, |t| t.saturating_sub(1));
        let episode = req.arguments.get("episode").and_then(Value::as_u64);
        let nodes = match episode {
            Some(n) => {
                let text = self.checked(&agent, &format!("epmem --print {n}"))?;
                Some(parse_nodes(&text))
            }
            None => None,
        };
        Ok(json!({
            "episodes": episodes,
            "episode": episode,
            "nodes": nodes,
            "links": self.memory_links(id, "epmem"),
        }))
    }

    fn rl(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let values = parse_rl(&self.checked(&agent, "print --rl")?);
        let decision = self.adapter()?.decision_count(&agent).unwrap_or(0);
        let mut state = self.shared.state.lock().unwrap();
        state.rl_watch = true;
        let thread = state.thread(id).ok_or("no such thread")?;
        push_rl_sample(&mut thread.rl_series, decision, &values);
        Ok(json!({ "values": values, "series": thread.rl_series }))
    }

    fn chunks(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let learned: Vec<String> = self
            .try_command(&agent, "print --chunks")?
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_whitespace().next().map(str::to_owned))
            .collect();
        let explained = self
            .try_command(&agent, "explain list-chunks")?
            .map(|t| parse_explained(&t))
            .unwrap_or_default();
        let explain = self.try_command(&agent, "explain all")?;
        Ok(json!({
            "learned": learned,
            "explained": explained,
            "explain": explain.is_some(),
            "explainAll": explain.is_some_and(|t| !t.contains("not currently")),
        }))
    }

    fn explain(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let name = req
            .arguments
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty() && !n.contains(char::is_whitespace))
            .ok_or("soar/explain needs a chunk name")?;
        let rule = self.checked(&agent, &format!("print --full {name}"))?;
        let mut sections = Vec::new();
        let explained = match self.try_command(&agent, &format!("explain chunk {name}"))? {
            Some(text) if !text.contains("Could not find") => {
                sections.push(json!({ "title": "Chunk with identities", "text": tidy(&text) }));
                true
            }
            _ => false,
        };
        if explained {
            for (title, command) in [
                ("Formation", "explain formation"),
                ("Constraints", "explain constraints"),
                ("Identity analysis", "explain identity"),
                ("Statistics", "explain stats"),
            ] {
                if let Some(text) = self.try_command(&agent, command)? {
                    sections.push(json!({ "title": title, "text": tidy(&text) }));
                }
            }
        }
        Ok(
            json!({ "name": name, "rule": rule.trim(), "explained": explained, "sections": sections }),
        )
    }

    fn set_explain_all(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let on = req
            .arguments
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let text = self.checked(
            &agent,
            if on {
                "explain all on"
            } else {
                "explain all off"
            },
        )?;
        Ok(json!({ "explainAll": on, "output": text.trim() }))
    }

    /// `stats`, firings per rule and the last run's outcome.
    fn current_stats(&self, id: i64, agent: &str) -> Result<RunSummary, String> {
        let stats = parse_stats(&self.checked(agent, "stats")?);
        let mut firings: Vec<(String, u64)> = parse_firing_counts(
            &self
                .try_command(agent, "firing-counts")?
                .unwrap_or_default(),
        )
        .into_iter()
        .collect();
        firings.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let chunks_learned = self
            .try_command(agent, "chunk")?
            .map(|t| parse_table(&t))
            .and_then(|rows| table_value(&rows, "Chunks learned").and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        let mut state = self.shared.state.lock().unwrap();
        let running = state.running;
        let mut sources: Vec<String> = state.rule_files.values().cloned().collect();
        sources.sort();
        sources.dedup();
        let thread = state.thread(id).ok_or("no such thread")?;
        let (outcome, reason) = match (&thread.last_run, running) {
            (_, true) => ("running".to_owned(), String::new()),
            (Some((text, is_error)), _) => (
                memories::run_outcome(text, *is_error).to_owned(),
                text.trim().to_owned(),
            ),
            (None, _) => ("stopped".to_owned(), String::new()),
        };
        Ok(RunSummary {
            agent: agent.to_owned(),
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            label: String::new(),
            sources,
            stats,
            outcome,
            reason,
            top_rules: firings,
            chunks_learned,
        })
    }

    fn stats(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let summary = self.current_stats(id, &agent)?;
        let mut out = serde_json::to_value(summary).map_err(|e| e.to_string())?;
        let mut state = self.shared.state.lock().unwrap();
        let thread = state.thread(id).ok_or("no such thread")?;
        out["series"] = json!(thread.perf_series);
        let counting = matches!(thread.token_track, TokenTrack::On | TokenTrack::Paused);
        if counting || !thread.token_series.is_empty() {
            out["tokens"] = json!(thin_peaks(&thread.token_series, TOKEN_PLOT_POINTS));
            out["tokenGaps"] = json!(token_gaps(&thread.token_series));
        }
        Ok(out)
    }

    fn save_run_summary(&self, req: &Request) -> Outcome {
        let (id, agent) = self.agent_arg(req)?;
        let mut summary = self.current_stats(id, &agent)?;
        summary.top_rules.truncate(TOP_RULES);
        summary.label = req
            .arguments
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let dir = summaries_dir(&req.arguments);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let safe: String = agent
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut path = dir.join(format!("{safe}-{}.json", summary.saved_at));
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(format!("{safe}-{}-{n}.json", summary.saved_at));
        }
        let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(json!({ "path": path, "summary": summary }))
    }
}

impl Shared {
    /// Samples RL values for each agent, after a stop, once a client has
    /// asked for them.
    pub(super) fn sample_rl(&self, agents: &[String]) {
        let Some(adapter) = self.state.lock().unwrap().adapter.clone() else {
            return;
        };
        for agent in agents {
            let Ok(out) = adapter.execute(agent, "print --rl") else {
                continue;
            };
            if out.is_error {
                continue;
            }
            let values = parse_rl(&out.text);
            let decision = adapter.decision_count(agent).unwrap_or(0);
            let mut state = self.state.lock().unwrap();
            let thread = state.thread_by_name(agent);
            push_rl_sample(&mut thread.rl_series, decision, &values);
        }
    }
}

impl Shared {
    /// Samples kernel time, firings and token memory for each agent at a
    /// stop, for the Statistics graphs (ms per decision, firings against
    /// token memory).
    pub(super) fn sample_perf(&self, agents: &[String]) {
        let Some(adapter) = self.state.lock().unwrap().adapter.clone() else {
            return;
        };
        for agent in agents {
            let Ok(out) = adapter.execute(agent, "stats") else {
                continue;
            };
            if out.is_error {
                continue;
            }
            let stats = parse_stats(&out.text);
            let token_bytes = adapter
                .execute(agent, "stats -m")
                .ok()
                .filter(|o| !o.is_error && !unsupported(&o.text))
                .and_then(|o| parse_token_bytes(&o.text));
            let sample = PerfSample {
                decision: stats.decisions,
                kernel_time: stats.kernel_time,
                firings: stats.firings,
                token_bytes,
            };
            let mut state = self.state.lock().unwrap();
            push_perf_sample(&mut state.thread_by_name(agent).perf_series, sample);
        }
        self.sample_tokens(&*adapter, agents);
    }

    /// Asks each agent's kernel, before its first run, whether its
    /// per-cycle table (`stats --track`) counts rete tokens, and leaves
    /// tracking on where it does (Soar-Rust), unless Fast Execution is on.
    /// Elsewhere tracking is turned back off: CSoar's table has no tokens
    /// and costs a database write per decision.
    pub(super) fn probe_tokens(&self) {
        let Some(adapter) = self.state.lock().unwrap().adapter.clone() else {
            return;
        };
        let Ok(agents) = adapter.agents() else {
            return;
        };
        {
            let _work = self.token_work.lock().unwrap();
            for agent in &agents {
                if self.token_track(agent) != TokenTrack::Unknown {
                    continue;
                }
                let ok = |cmd: &str| {
                    adapter
                        .execute(agent, cmd)
                        .ok()
                        .filter(|o| !o.is_error && !unsupported(&o.text))
                };
                let on = ok("stats --track").is_some()
                    && ok("stats --cycle-csv")
                        .is_some_and(|o| parse_cycle_tokens(&o.text).is_some());
                if !on {
                    let _ = adapter.execute(agent, "stats --stop-track");
                }
                let track = if on { TokenTrack::On } else { TokenTrack::Off };
                self.set_token_track(agent, track);
            }
        }
        self.pause_or_resume_tokens(&*adapter, &agents);
    }

    /// Stops the kernel's token tracking while Fast Execution is on, after
    /// reading what it has, and starts it again afterwards: the table would
    /// otherwise grow by a row a decision until the next stop.
    pub(super) fn pause_or_resume_tokens(&self, adapter: &dyn KernelAdapter, agents: &[String]) {
        let _work = self.token_work.lock().unwrap();
        // Read once the lock is held, so the last switch wins.
        let fast = self.state.lock().unwrap().fast;
        for agent in agents {
            if fast && self.token_track(agent) == TokenTrack::On {
                if self.read_tokens(adapter, agent) {
                    let _ = adapter.execute(agent, "stats --stop-track");
                    self.set_token_track(agent, TokenTrack::Paused);
                }
            } else if !fast && self.token_track(agent) == TokenTrack::Paused {
                let _ = adapter.execute(agent, "stats --track");
                self.set_token_track(agent, TokenTrack::On);
            }
        }
    }

    /// Reads the decisions tracked since the last stop and empties the
    /// kernel's table (stop and start tracking again), so each stop reads
    /// only what is new and the kernel keeps no more than one run's rows.
    fn sample_tokens(&self, adapter: &dyn KernelAdapter, agents: &[String]) {
        let _work = self.token_work.lock().unwrap();
        for agent in agents {
            if self.token_track(agent) == TokenTrack::On && self.read_tokens(adapter, agent) {
                let _ = adapter.execute(agent, "stats --stop-track");
                let _ = adapter.execute(agent, "stats --track");
            }
        }
    }

    /// Adds the rows in the kernel's table to the agent's series. False when
    /// the user has turned tracking off, which ends sampling.
    fn read_tokens(&self, adapter: &dyn KernelAdapter, agent: &str) -> bool {
        let rows = adapter
            .execute(agent, "stats --cycle-csv")
            .ok()
            .filter(|o| !o.is_error)
            .and_then(|o| parse_cycle_tokens(&o.text));
        let Some(rows) = rows else {
            self.set_token_track(agent, TokenTrack::Off);
            return false;
        };
        let mut state = self.state.lock().unwrap();
        push_token_rows(&mut state.thread_by_name(agent).token_series, rows);
        true
    }

    fn token_track(&self, agent: &str) -> TokenTrack {
        self.state.lock().unwrap().thread_by_name(agent).token_track
    }

    fn set_token_track(&self, agent: &str, track: TokenTrack) {
        self.state.lock().unwrap().thread_by_name(agent).token_track = track;
    }
}

/// Adds decisions' token counts. A decision at or before one already kept
/// means the agent went back (or was reset): the later ones are dropped.
fn push_token_rows(series: &mut Vec<(u64, u64)>, rows: Vec<(u64, u64)>) {
    if let Some(&(first, _)) = rows.first() {
        let keep = series.partition_point(|&(d, _)| d < first);
        series.truncate(keep);
    }
    series.extend(rows);
    if series.len() > MAX_TOKEN_POINTS {
        series.drain(..series.len() - MAX_TOKEN_POINTS);
    }
}

/// The stretches of decisions, as `(first, last)`, that were not counted
/// between ones that were: tracking was paused by Fast Execution.
fn token_gaps(series: &[(u64, u64)]) -> Vec<(u64, u64)> {
    series
        .windows(2)
        .filter(|w| w[1].0 > w[0].0 + 1)
        .map(|w| (w[0].0 + 1, w[1].0 - 1))
        .collect()
}

/// About `max` points: the series cut into equal runs, each shown by its
/// highest count, so peaks survive. No run spans a gap in the decisions.
fn thin_peaks(series: &[(u64, u64)], max: usize) -> Vec<(u64, u64)> {
    if series.len() <= max {
        return series.to_vec();
    }
    let size = series.len().div_ceil(max);
    series
        .chunk_by(|a, b| b.0 <= a.0 + 1)
        .flat_map(|unbroken| unbroken.chunks(size))
        .filter_map(|c| {
            c.iter()
                .copied()
                .max_by_key(|&(d, n)| (n, std::cmp::Reverse(d)))
        })
        .collect()
}

/// Adds a sample, replacing the last one when the decision is the same.
/// A count that went down means the agent was reset: the series restarts.
fn push_perf_sample(series: &mut Vec<PerfSample>, sample: PerfSample) {
    match series.last_mut() {
        Some(last) if last.decision == sample.decision => *last = sample,
        Some(last) if last.decision > sample.decision || last.firings > sample.firings => {
            series.clear();
            series.push(sample);
        }
        _ => series.push(sample),
    }
    if series.len() > MAX_RL_SAMPLES {
        series.drain(..series.len() - MAX_RL_SAMPLES);
    }
}

/// Adds a sample when the decision or the values changed.
fn push_rl_sample(series: &mut Vec<RlSample>, decision: u64, values: &[memories::RlValue]) {
    let sample = RlSample {
        decision,
        values: values.iter().map(|v| (v.rule.clone(), v.value)).collect(),
    };
    match series.last_mut() {
        Some(last) if last.decision == decision => *last = sample,
        Some(last) if last.values == sample.values => {}
        _ => series.push(sample),
    }
    if series.len() > MAX_RL_SAMPLES {
        series.drain(..series.len() - MAX_RL_SAMPLES);
    }
}

/// WMEs reachable from `id`, at most `depth` levels down.
fn subtree<'a>(wmes: &'a [Wme], id: &str, depth: u32, out: &mut Vec<&'a Wme>) {
    if depth == 0 || out.iter().any(|w| w.id == id) {
        return;
    }
    let children: Vec<&Wme> = wmes.iter().filter(|w| w.id == id).collect();
    out.extend(children.iter().copied());
    for w in children {
        subtree(wmes, &w.value, depth - 1, out);
    }
}

/// Whether a command's answer says the kernel has no such module or
/// command: Soar-Rust answers with a warning (not an error), such as
/// "Warning: 'explain' is not supported (the feature is excluded)."
pub(crate) fn unsupported(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("Warning:") && (t.contains("not supported") || t.contains("not yet implemented"))
}

/// Drops the trailing help box `explain` prints after each explanation.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .position(|l| l.trim_start().starts_with("- explain "))
        .map_or(lines.len(), |i| i.saturating_sub(1));
    lines[..end].join("\n").trim_matches('\n').to_owned()
}

fn summaries_dir(args: &Value) -> PathBuf {
    match args.get("directory").and_then(Value::as_str) {
        Some(d) if !d.is_empty() => d.into(),
        _ => default_summaries_dir(),
    }
}

/// Where run summaries are saved unless a directory is given: kept across
/// sessions, so runs can be compared over time.
pub fn default_summaries_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match home {
        Some(h) => PathBuf::from(h).join(".soar-debugger").join("runs"),
        None => std::env::temp_dir().join("soar-debugger-runs"),
    }
}

fn run_summaries(args: &Value) -> Outcome {
    let dir = summaries_dir(args);
    let agent = args.get("agent").and_then(Value::as_str);
    let mut out: Vec<(PathBuf, RunSummary)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(s) = serde_json::from_str::<RunSummary>(&text) else {
                continue;
            };
            if agent.is_none_or(|a| a == s.agent) {
                out.push((path, s));
            }
        }
    }
    out.sort_by(|a, b| a.1.saved_at.cmp(&b.1.saved_at).then_with(|| a.0.cmp(&b.0)));
    if out.len() > MAX_SUMMARIES {
        out.drain(..out.len() - MAX_SUMMARIES);
    }
    let list: Vec<Value> = out
        .into_iter()
        .map(|(path, s)| json!({ "path": path, "summary": s }))
        .collect();
    Ok(json!({ "directory": dir, "summaries": list }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_unsupported_answers() {
        assert!(unsupported(
            "Warning: 'explain' is not supported (the feature is excluded)."
        ));
        assert!(unsupported(
            "Warning: print option 'filename' is not yet implemented"
        ));
        assert!(!unsupported("learning is off"));
        assert!(!unsupported("Explanation-Based Chunking Summary"));
    }

    #[test]
    fn perf_series_restarts_after_a_reset() {
        let s = |decision, firings| PerfSample {
            decision,
            kernel_time: 0.0,
            firings,
            token_bytes: None,
        };
        let mut series = Vec::new();
        push_perf_sample(&mut series, s(1, 2));
        push_perf_sample(&mut series, s(5, 9));
        push_perf_sample(&mut series, s(5, 10));
        assert_eq!(series, [s(1, 2), s(5, 10)]);
        push_perf_sample(&mut series, s(2, 3));
        assert_eq!(series, [s(2, 3)]);
    }

    #[test]
    fn token_rows_drop_what_a_step_back_replaces() {
        let mut series = Vec::new();
        push_token_rows(&mut series, vec![(1, 10), (2, 12), (3, 15)]);
        push_token_rows(&mut series, vec![(4, 11)]);
        assert_eq!(series, [(1, 10), (2, 12), (3, 15), (4, 11)]);
        push_token_rows(&mut series, vec![(3, 9), (4, 9)]);
        assert_eq!(series, [(1, 10), (2, 12), (3, 9), (4, 9)]);
        push_token_rows(&mut series, vec![]);
        assert_eq!(series.len(), 4);
    }

    #[test]
    fn thinning_keeps_peaks() {
        let series: Vec<(u64, u64)> = (1..=10).map(|d| (d, if d == 7 { 99 } else { d })).collect();
        assert_eq!(thin_peaks(&series, 20), series);
        assert_eq!(thin_peaks(&series, 2), [(5, 5), (7, 99)]);
    }

    #[test]
    fn finds_token_gaps_and_keeps_them_when_thinning() {
        let series = [(1, 9), (2, 1), (3, 1), (10, 4), (11, 7)];
        assert_eq!(token_gaps(&series), [(4, 9)]);
        assert_eq!(token_gaps(&series[..3]), []);
        assert_eq!(thin_peaks(&series, 1), [(1, 9), (11, 7)]);
    }

    fn wme(t: u64, id: &str, attr: &str, value: &str) -> Wme {
        Wme {
            timetag: t,
            id: id.into(),
            attr: attr.into(),
            value: value.into(),
            acceptable: false,
        }
    }

    #[test]
    fn subtree_stops_at_depth_and_cycles() {
        let wmes = vec![
            wme(1, "C1", "query", "Q1"),
            wme(2, "Q1", "name", "alpha"),
            wme(3, "Q1", "back", "C1"),
        ];
        let mut out = Vec::new();
        subtree(&wmes, "C1", 4, &mut out);
        assert_eq!(out.len(), 3);
        let mut out = Vec::new();
        subtree(&wmes, "C1", 1, &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn rl_samples_only_on_change() {
        let v = |x| {
            vec![memories::RlValue {
                rule: "r".into(),
                value: x,
                updates: 1,
            }]
        };
        let mut s = Vec::new();
        push_rl_sample(&mut s, 1, &v(0.0));
        push_rl_sample(&mut s, 2, &v(0.0));
        push_rl_sample(&mut s, 3, &v(0.5));
        push_rl_sample(&mut s, 3, &v(0.7));
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].decision, 3);
        assert_eq!(s[1].values[0].1, 0.7);
    }

    #[test]
    fn tidy_drops_help_box() {
        let text = "Now explaining x.\nsp {x}\n\n------\n- explain f    Explain\n------\n";
        assert_eq!(tidy(text), "Now explaining x.\nsp {x}");
    }

    #[test]
    fn summaries_round_trip() {
        let dir = std::env::temp_dir().join(format!("soar-runs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = RunSummary {
            agent: "soar".into(),
            saved_at: 5,
            label: "v1".into(),
            sources: vec![],
            stats: Default::default(),
            outcome: "halted".into(),
            reason: String::new(),
            top_rules: vec![("r".into(), 3)],
            chunks_learned: 0,
        };
        std::fs::write(dir.join("a.json"), serde_json::to_string(&s).unwrap()).unwrap();
        std::fs::write(dir.join("junk.json"), "{").unwrap();
        let out = run_summaries(&json!({ "directory": dir })).unwrap();
        assert_eq!(out["summaries"].as_array().unwrap().len(), 1);
        assert_eq!(out["summaries"][0]["summary"]["label"], "v1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
