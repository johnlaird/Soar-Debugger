//! The decision history: an on-disk event store of every decision's
//! working-memory changes, operators, impasses and firings, so an earlier
//! decision can be inspected after the agent has moved on.
//!
//! With a Soar 9.6 kernel over SML the history is recorded from the trace:
//! while recording, the session asks the kernel to trace decisions, rule
//! firings and WME changes, whatever watch level the user chose, and keeps
//! out of the visible trace whatever the user's own level would not show
//! (see [`TraceSettings`]).
//!
//! The store is one append-only file of JSON lines per agent:
//!
//! - `{"d":N}` starts decision N;
//! - `{"a":[timetag,id,attr,value,acceptable]}` and `{"r":[…]}` add and
//!   remove a WME;
//! - `{"k":N,"w":[[…],…]}` is a keyframe: all of working memory.
//!
//! Keyframes are written at every stop (from `print --internal`, which also
//! checks the recording) and every [`KEYFRAME_INTERVAL`] decisions (from the
//! recorded model). Working memory at decision N is rebuilt from the latest
//! keyframe before the end of N, plus the changes recorded after it.
//!
//! Small per-decision summaries (operators and impasses by goal depth,
//! firing counts, output commands, errors, breakpoint hits) stay in memory
//! for the timeline.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::{GoalState, SelectedOperator, Snapshot, Wme, is_identifier};
use crate::trace::{TraceItem, TraceKind, WmeRef};

/// Decisions between keyframes written from the recorded model.
pub const KEYFRAME_INTERVAL: u64 = 500;

/// The trace settings of an agent, as `trace` (with no arguments) reports
/// them. Only the settings the debugger records with are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSettings {
    pub decisions: bool,
    pub phases: bool,
    pub default_rules: bool,
    pub user_rules: bool,
    pub chunks: bool,
    pub justifications: bool,
    pub templates: bool,
    pub wmes: bool,
    pub preferences: bool,
}

impl TraceSettings {
    /// Soar's default, watch level 1.
    pub const LEVEL_1: TraceSettings = TraceSettings {
        decisions: true,
        phases: false,
        default_rules: false,
        user_rules: false,
        chunks: false,
        justifications: false,
        templates: false,
        wmes: false,
        preferences: false,
    };

    /// What recording needs: decisions, phases (to tell where a decision
    /// cycle starts), every kind of firing and WMEs.
    pub const RECORDING: TraceSettings = TraceSettings {
        decisions: true,
        phases: true,
        default_rules: true,
        user_rules: true,
        chunks: true,
        justifications: true,
        templates: true,
        wmes: true,
        preferences: false,
    };

    /// Reads the raw output of `trace` with no arguments: lines such as
    /// `Phases ...... on   -p, --phases`.
    pub fn parse(text: &str) -> Option<TraceSettings> {
        let mut s = TraceSettings::default();
        let mut found = 0;
        for line in text.lines() {
            let on = line.split_whitespace().any(|w| w == "on");
            let flag = |name: &str| line.contains(name);
            let slot = if flag("--decisions") {
                &mut s.decisions
            } else if flag("--phases") {
                &mut s.phases
            } else if flag("--default") {
                &mut s.default_rules
            } else if flag("--user") {
                &mut s.user_rules
            } else if flag("--chunks") && !flag("--chunk-warnings") {
                &mut s.chunks
            } else if flag("--justifications") {
                &mut s.justifications
            } else if flag("--template") {
                &mut s.templates
            } else if flag("--wmes") && !flag("--nowmes") {
                &mut s.wmes
            } else if flag("--preferences") {
                &mut s.preferences
            } else {
                continue;
            };
            *slot = on;
            found += 1;
        }
        (found >= 3).then_some(s)
    }

    /// The union of two settings.
    pub fn with(self, o: TraceSettings) -> TraceSettings {
        TraceSettings {
            decisions: self.decisions || o.decisions,
            phases: self.phases || o.phases,
            default_rules: self.default_rules || o.default_rules,
            user_rules: self.user_rules || o.user_rules,
            chunks: self.chunks || o.chunks,
            justifications: self.justifications || o.justifications,
            templates: self.templates || o.templates,
            wmes: self.wmes || o.wmes,
            preferences: self.preferences || o.preferences,
        }
    }

    fn firings(&self) -> bool {
        self.default_rules
            || self.user_rules
            || self.chunks
            || self.justifications
            || self.templates
    }

    /// The `trace` command that sets exactly these settings (from any
    /// others), leaving the settings the debugger does not track alone.
    pub fn command(&self) -> String {
        let flag = |on: bool, f: &str| format!(" {f}{}", if on { "" } else { " remove" });
        let mut c = String::from("trace");
        // `trace -X remove` turns a flag off in Soar 9.6.
        for (on, f) in [
            (self.decisions, "-d"),
            (self.phases, "-p"),
            (self.default_rules, "-D"),
            (self.user_rules, "-u"),
            (self.chunks, "-c"),
            (self.justifications, "-j"),
            (self.templates, "-T"),
            (self.wmes, "-w"),
            (self.preferences, "-r"),
        ] {
            c.push_str(&flag(on, f));
        }
        c
    }

    /// Whether a trace line would show at these settings. Lines the
    /// settings do not govern (prints, messages, errors) always show.
    pub fn shows(&self, kind: TraceKind) -> bool {
        match kind {
            TraceKind::Decision | TraceKind::State => self.decisions,
            TraceKind::Phase | TraceKind::Subphase => self.phases,
            TraceKind::Firing | TraceKind::Retraction => self.firings(),
            TraceKind::WmeAdd | TraceKind::WmeRemove => self.wmes,
            TraceKind::Preference => self.preferences,
            _ => true,
        }
    }
}

/// Whether a command typed at the prompt changes the agent's trace
/// settings, so the debugger must read them again.
pub fn changes_trace_settings(command: &str) -> bool {
    let first = command.split_whitespace().next().unwrap_or("");
    matches!(first, "watch" | "trace" | "w") && command.split_whitespace().count() > 1
}

/// Whether a command resets the agent (decision counts start again).
pub fn resets_agent(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().take(2).collect();
    matches!(
        words.as_slice(),
        ["init-soar", ..] | ["init", ..] | ["soar", "init"]
    )
}

/// Whether a command only reads (so working memory is unchanged after it).
pub fn is_read_only(command: &str) -> bool {
    let first = command.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "print"
            | "p"
            | "preferences"
            | "pref"
            | "matches"
            | "firing-counts"
            | "fc"
            | "help"
            | "stats"
            | "trace"
            | "watch"
            | "w"
            | "echo"
            | "pwd"
            | "ls"
            | "dirs"
            | "alias"
            | "explain"
            | "wmes"
            | "version"
    ) || first.is_empty()
}

/// One line of the goal stack's history: an operator selected or a
/// substate created at a depth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackLine {
    pub depth: u32,
    /// `operator` or `state`.
    pub kind: String,
    pub id: String,
    /// The operator's name, or the impasse (`state no-change`).
    pub name: String,
}

/// What the timeline shows of one decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionRecord {
    pub decision: u64,
    /// Where the decision starts in the store.
    #[serde(skip)]
    pub offset: u64,
    /// Where the decision starts in the visible trace.
    pub trace_index: u64,
    pub lines: Vec<StackLine>,
    pub firings: u32,
    pub changes: u32,
    /// Commands put on the output link (their attributes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// Breakpoints hit in this decision.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<u32>,
    /// Semantic and episodic memory activity (stage 5): commands put on a
    /// `^smem.command` or `^epmem.command` link and results on the
    /// `^result` link, such as `smem query`, `smem success`,
    /// `epmem memory-id 12`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<String>,
    /// Working-memory size at the end of the decision, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wm_size: Option<u64>,
    /// Started by its input phase; its decision line has not come yet.
    #[serde(skip)]
    pub pending: bool,
    /// Where the decision ends in the store, when that is not where the
    /// next one starts (the history was rewound past it).
    #[serde(skip)]
    pub end: Option<u64>,
}

impl DecisionRecord {
    fn new(decision: u64, offset: u64, trace_index: u64) -> Self {
        Self {
            decision,
            offset,
            trace_index,
            lines: Vec::new(),
            firings: 0,
            changes: 0,
            outputs: Vec::new(),
            errors: Vec::new(),
            hits: Vec::new(),
            memory: Vec::new(),
            wm_size: None,
            pending: false,
            end: None,
        }
    }
}

/// What one trace item meant to the history, for breakpoints to test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed {
    Decision(u64),
    Operator {
        depth: u32,
        id: String,
        name: String,
    },
    Impasse {
        depth: u32,
        id: String,
        impasse: String,
    },
    Firing(String),
    Added(Wme),
    Removed(Wme),
    /// A command added to the output link.
    Output(Wme),
    /// A WME added or removed under the input link.
    Input(Wme),
}

#[derive(Debug, Clone, Copy)]
struct KeyframeRef {
    decision: u64,
    offset: u64,
}

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

/// The decisions kept per rule for its firing history (the oldest go first).
const MAX_RULE_FIRINGS: usize = 20_000;

/// One agent's history.
pub struct History {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
    /// Bytes written so far: the store's length.
    offset: u64,
    decisions: Vec<DecisionRecord>,
    keyframes: Vec<KeyframeRef>,
    /// Working memory as recorded, once a keyframe has been taken.
    live: Option<BTreeMap<u64, Wme>>,
    /// The decision the agent is in.
    current: u64,
    /// Decisions where the recording did not match the kernel.
    gaps: Vec<u64>,
    /// Each rule's firings: decision, how many, and the trace line they
    /// would stand at. Kept whatever the user's watch level shows.
    rule_firings: HashMap<String, Vec<(u64, u32, u64)>>,
    output_link: Option<String>,
    input_ids: HashSet<String>,
    /// Identifiers of `^smem`/`^epmem` links, and of their `^command` and
    /// `^result` links, with the module and the part.
    memory_links: HashMap<String, (&'static str, MemoryPart)>,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryPart {
    Link,
    Command,
    Result,
}

/// The most memory events kept for one decision.
const MAX_MEMORY_EVENTS: usize = 20;

impl History {
    /// A history stored in a new file in `dir`.
    pub fn new(dir: &Path, agent: &str) -> Self {
        let n = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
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
        let path = dir.join(format!("{}-{n}-{safe}.events", std::process::id()));
        let (writer, error) = match std::fs::create_dir_all(dir).and_then(|()| File::create(&path))
        {
            Ok(f) => (Some(BufWriter::new(f)), None),
            Err(e) => (None, Some(format!("{}: {e}", path.display()))),
        };
        Self {
            path,
            writer,
            offset: 0,
            decisions: Vec::new(),
            keyframes: Vec::new(),
            live: None,
            current: 0,
            gaps: Vec::new(),
            rule_firings: HashMap::new(),
            output_link: None,
            input_ids: HashSet::new(),
            memory_links: HashMap::new(),
            error,
        }
    }

    /// The default directory for history files.
    pub fn default_dir() -> PathBuf {
        std::env::temp_dir().join("soar-debugger-history")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn current(&self) -> u64 {
        self.current
    }

    pub fn gaps(&self) -> &[u64] {
        &self.gaps
    }

    /// The decisions in which `rule` fired, with how often and the trace
    /// line the firings stand at (or would, were they shown).
    pub fn rule_firings(&self, rule: &str) -> &[(u64, u32, u64)] {
        self.rule_firings.get(rule).map_or(&[], Vec::as_slice)
    }

    /// The store's size in bytes.
    pub fn size(&self) -> u64 {
        self.offset
    }

    pub fn has_baseline(&self) -> bool {
        self.live.is_some()
    }

    /// The first and last recorded decisions.
    pub fn range(&self) -> Option<(u64, u64)> {
        Some((
            self.decisions.first()?.decision,
            self.decisions.last()?.decision,
        ))
    }

    fn write(&mut self, line: &Value) {
        let Some(w) = &mut self.writer else { return };
        let mut text = line.to_string();
        text.push('\n');
        if let Err(e) = w.write_all(text.as_bytes()) {
            self.error = Some(e.to_string());
            self.writer = None;
            return;
        }
        self.offset += text.len() as u64;
    }

    fn write_keyframe(&mut self, wmes: &[Wme]) {
        let offset = self.offset;
        let rows: Vec<Value> = wmes.iter().map(wme_json).collect();
        self.write(&json!({ "k": self.current, "w": rows }));
        self.keyframes.push(KeyframeRef {
            decision: self.current,
            offset,
        });
    }

    /// Records working memory as the kernel reports it at a stop. If the
    /// recording disagrees, the decision is marked as a gap. Returns
    /// whether the recording matched.
    pub fn keyframe(&mut self, snapshot: &Snapshot) -> bool {
        let matched = match &self.live {
            Some(live) => {
                live.len() == snapshot.wmes.len()
                    && snapshot.wmes.iter().all(|w| live.contains_key(&w.timetag))
            }
            None => true,
        };
        if !matched && self.gaps.last() != Some(&self.current) {
            self.gaps.push(self.current);
        }
        if snapshot.decision > self.current {
            self.current = snapshot.decision;
        }
        let live: BTreeMap<u64, Wme> = snapshot
            .wmes
            .iter()
            .map(|w| (w.timetag, w.clone()))
            .collect();
        self.find_links(&live);
        self.live = Some(live);
        self.write_keyframe(&snapshot.wmes);
        matched
    }

    fn find_links(&mut self, live: &BTreeMap<u64, Wme>) {
        if let Some(w) = live.values().find(|w| w.attr == "output-link") {
            self.output_link = Some(w.value.clone());
        }
        if let Some(input) = live.values().find(|w| w.attr == "input-link") {
            let mut ids = HashSet::from([input.value.clone()]);
            // Everything reachable from the input link.
            loop {
                let before = ids.len();
                for w in live.values() {
                    if ids.contains(&w.id) && is_identifier(&w.value) {
                        ids.insert(w.value.clone());
                    }
                }
                if ids.len() == before {
                    break;
                }
            }
            self.input_ids = ids;
        }
        self.memory_links.clear();
        for w in live.values() {
            self.note_memory_link(w);
        }
        // Command and result links come after the link itself.
        for w in live.values() {
            self.note_memory_link(w);
        }
    }

    /// Notes a WME that makes an `^smem`/`^epmem` link or one of its parts;
    /// returns the memory event the WME stands for, if any.
    fn note_memory_link(&mut self, w: &Wme) -> Option<String> {
        if !is_identifier(&w.value) {
            if let Some((module, MemoryPart::Result)) = self.memory_links.get(&w.id) {
                return Some(format!("{module} {} {}", w.attr, w.value));
            }
            return None;
        }
        match (w.attr.as_str(), self.memory_links.get(&w.id).copied()) {
            ("smem", None) => {
                self.memory_links
                    .insert(w.value.clone(), ("smem", MemoryPart::Link));
                None
            }
            ("epmem", None) => {
                self.memory_links
                    .insert(w.value.clone(), ("epmem", MemoryPart::Link));
                None
            }
            ("command", Some((m, MemoryPart::Link))) => {
                self.memory_links
                    .insert(w.value.clone(), (m, MemoryPart::Command));
                None
            }
            ("result", Some((m, MemoryPart::Link))) => {
                self.memory_links
                    .insert(w.value.clone(), (m, MemoryPart::Result));
                None
            }
            (attr, Some((m, MemoryPart::Command | MemoryPart::Result))) => {
                Some(format!("{m} {attr}"))
            }
            _ => None,
        }
    }

    /// Records one trace item; `trace_index` is where the next visible
    /// trace line will go. Returns what the item meant.
    pub fn observe(&mut self, item: &TraceItem, trace_index: u64) -> Vec<Observed> {
        let mut seen = Vec::new();
        match item.kind() {
            // A decision cycle starts with its input phase: what the input
            // and proposal phases change belongs to the decision they lead to.
            TraceKind::Phase if item.text.starts_with("--- Input") => {
                if !self.decisions.last().is_some_and(|r| r.pending) {
                    let d = self.current + 1;
                    self.start_decision(d, trace_index, &mut seen);
                    if let Some(rec) = self.decisions.last_mut() {
                        rec.pending = true;
                    }
                }
            }
            TraceKind::Decision | TraceKind::State => {
                if let Some(d) = item.decision {
                    self.start_decision(d, trace_index, &mut seen);
                }
                let depth = item.depth.unwrap_or(1);
                let line = if let Some(op) = &item.operator {
                    seen.push(Observed::Operator {
                        depth,
                        id: op.id.clone(),
                        name: op.name.clone(),
                    });
                    StackLine {
                        depth,
                        kind: "operator".into(),
                        id: op.id.clone(),
                        name: op.name.clone(),
                    }
                } else {
                    let id = item.state.clone().unwrap_or_default();
                    let impasse = impasse_of(&item.text);
                    seen.push(Observed::Impasse {
                        depth,
                        id: id.clone(),
                        impasse: impasse.clone(),
                    });
                    StackLine {
                        depth,
                        kind: "state".into(),
                        id,
                        name: impasse,
                    }
                };
                if let Some(rec) = self.decisions.last_mut() {
                    rec.lines.push(line);
                }
            }
            TraceKind::Firing => {
                if let Some(rule) = &item.rule {
                    seen.push(Observed::Firing(rule.clone()));
                    let decision = self.decisions.last().map_or(self.current, |r| r.decision);
                    let fired = self.rule_firings.entry(rule.clone()).or_default();
                    match fired.last_mut() {
                        Some(last) if last.0 == decision => last.1 += 1,
                        _ => {
                            if fired.len() >= MAX_RULE_FIRINGS {
                                fired.drain(..MAX_RULE_FIRINGS / 4);
                            }
                            fired.push((decision, 1, trace_index));
                        }
                    }
                }
                if let Some(rec) = self.decisions.last_mut() {
                    rec.firings += 1;
                }
            }
            TraceKind::WmeAdd | TraceKind::WmeRemove => {
                if let Some(w) = &item.wme {
                    let wme = to_wme(w);
                    let added = item.kind() == TraceKind::WmeAdd;
                    self.change(wme, added, &mut seen);
                }
            }
            TraceKind::Error | TraceKind::Warning => {
                if let Some(rec) = self.decisions.last_mut()
                    && rec.errors.len() < 20
                {
                    rec.errors.push(item.text.clone());
                }
            }
            _ => {}
        }
        seen
    }

    fn start_decision(&mut self, d: u64, trace_index: u64, seen: &mut Vec<Observed>) {
        if let Some(rec) = self.decisions.last_mut()
            && rec.pending
        {
            // The decision line of a cycle its input phase started.
            rec.pending = false;
            rec.trace_index = trace_index;
            if rec.decision != d {
                rec.decision = d;
                self.current = d;
            }
            seen.push(Observed::Decision(d));
            return;
        }
        if self.decisions.last().is_some_and(|r| r.decision == d) {
            return;
        }
        self.current = d;
        let offset = self.offset;
        self.write(&json!({ "d": d }));
        self.decisions
            .push(DecisionRecord::new(d, offset, trace_index));
        seen.push(Observed::Decision(d));
        let since = self.keyframes.last().map_or(0, |k| k.decision);
        if d.saturating_sub(since) >= KEYFRAME_INTERVAL
            && let Some(live) = &self.live
        {
            let wmes: Vec<Wme> = live.values().cloned().collect();
            self.write_keyframe(&wmes);
        }
    }

    fn change(&mut self, wme: Wme, added: bool, seen: &mut Vec<Observed>) {
        self.write(&json!({ (if added { "a" } else { "r" }): wme_json(&wme) }));
        if let Some(rec) = self.decisions.last_mut() {
            rec.changes += 1;
        }
        if added {
            if wme.attr == "output-link" {
                self.output_link = Some(wme.value.clone());
            }
            if wme.attr == "input-link" {
                self.input_ids.insert(wme.value.clone());
            }
            if self.input_ids.contains(&wme.id) && is_identifier(&wme.value) {
                self.input_ids.insert(wme.value.clone());
            }
            if self.output_link.as_deref() == Some(wme.id.as_str()) {
                if let Some(rec) = self.decisions.last_mut()
                    && rec.outputs.len() < 20
                {
                    rec.outputs.push(wme.attr.clone());
                }
                seen.push(Observed::Output(wme.clone()));
            }
        }
        if self.input_ids.contains(&wme.id) {
            seen.push(Observed::Input(wme.clone()));
        }
        if added
            && let Some(event) = self.note_memory_link(&wme)
            && let Some(rec) = self.decisions.last_mut()
            && rec.memory.len() < MAX_MEMORY_EVENTS
        {
            rec.memory.push(event);
        }
        if let Some(live) = &mut self.live {
            if added {
                live.insert(wme.timetag, wme.clone());
            } else {
                live.remove(&wme.timetag);
            }
            if let Some(rec) = self.decisions.last_mut() {
                rec.wm_size = Some(live.len() as u64);
            }
        }
        seen.push(if added {
            Observed::Added(wme)
        } else {
            Observed::Removed(wme)
        });
    }

    /// Marks a breakpoint hit in the current decision.
    pub fn mark_hit(&mut self, breakpoint: u32) {
        if let Some(rec) = self.decisions.last_mut()
            && !rec.hits.contains(&breakpoint)
        {
            rec.hits.push(breakpoint);
        }
    }

    /// Decision records from `from` to `to`, both included.
    pub fn records(&self, from: u64, to: u64) -> &[DecisionRecord] {
        let a = self.decisions.partition_point(|r| r.decision < from);
        let b = self.decisions.partition_point(|r| r.decision <= to);
        &self.decisions[a..b.max(a)]
    }

    pub fn record(&self, d: u64) -> Option<&DecisionRecord> {
        let i = self.decisions.partition_point(|r| r.decision < d);
        self.decisions.get(i).filter(|r| r.decision == d)
    }

    /// The goal stack at the end of decision `d`, from the recorded lines.
    pub fn stack_at(&self, d: u64) -> Vec<GoalState> {
        let mut stack = vec![GoalState {
            id: "S1".into(),
            depth: 1,
            impasse: None,
            operator: None,
            start_decision: None,
            trace_index: None,
        }];
        for rec in self.records(0, d) {
            for line in &rec.lines {
                let depth = line.depth.max(1) as usize;
                if line.kind == "operator" {
                    stack.truncate(depth);
                    if let Some(s) = stack.get_mut(depth - 1) {
                        s.operator = Some(SelectedOperator {
                            id: line.id.clone(),
                            name: line.name.clone(),
                        });
                    }
                } else if depth == 1 {
                    stack = vec![GoalState {
                        id: line.id.clone(),
                        depth: 1,
                        impasse: None,
                        operator: None,
                        start_decision: Some(rec.decision),
                        trace_index: Some(rec.trace_index),
                    }];
                } else {
                    stack.truncate(depth - 1);
                    // Only an operator no-change impasse leaves the state
                    // above with its operator: a tie, a conflict or a state
                    // no-change means none is selected there any more.
                    if line.name != "operator no-change"
                        && let Some(above) = stack.last_mut()
                    {
                        above.operator = None;
                    }
                    stack.push(GoalState {
                        id: line.id.clone(),
                        depth: depth as u32,
                        impasse: Some(line.name.clone()),
                        operator: None,
                        start_decision: Some(rec.decision),
                        trace_index: Some(rec.trace_index),
                    });
                }
            }
        }
        stack
    }

    fn flush(&mut self) {
        if let Some(w) = &mut self.writer
            && let Err(e) = w.flush()
        {
            self.error = Some(e.to_string());
        }
    }

    /// Where decision `d` ends in the store.
    fn end_of(&self, d: u64) -> u64 {
        if let Some(end) = self.record(d).and_then(|r| r.end) {
            return end;
        }
        let i = self.decisions.partition_point(|r| r.decision <= d);
        self.decisions.get(i).map_or(self.offset, |r| r.offset)
    }

    /// Reads store lines from `from` to `to`.
    fn read_lines(&mut self, from: u64, to: u64, mut f: impl FnMut(&Value)) -> Result<(), String> {
        self.flush();
        let file = File::open(&self.path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(file);
        reader
            .seek(SeekFrom::Start(from))
            .map_err(|e| e.to_string())?;
        let mut pos = from;
        let mut line = String::new();
        while pos < to {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            pos += n as u64;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                f(&v);
            }
        }
        Ok(())
    }

    /// Cuts the history back to the end of decision `d`, after the agent
    /// was restored there (stage 6): later decisions leave the timeline and
    /// recording goes on from `d`. The store keeps the dropped lines, which
    /// nothing reads again; a keyframe after them starts the new branch.
    pub fn rewind(&mut self, d: u64) -> Result<(), String> {
        if d >= self.current {
            return Ok(());
        }
        let snapshot = self.snapshot_at(d)?;
        let end = self.end_of(d);
        self.decisions.retain(|r| r.decision <= d);
        if let Some(last) = self.decisions.last_mut() {
            last.end = Some(end);
            last.pending = false;
        }
        self.keyframes.retain(|k| k.decision <= d && k.offset < end);
        self.gaps.retain(|g| *g <= d);
        for fired in self.rule_firings.values_mut() {
            fired.retain(|f| f.0 <= d);
        }
        self.current = d;
        self.live = Some(
            snapshot
                .wmes
                .iter()
                .map(|w| (w.timetag, w.clone()))
                .collect(),
        );
        self.write_keyframe(&snapshot.wmes);
        Ok(())
    }

    /// Working memory at the end of decision `d`, rebuilt from the store.
    pub fn snapshot_at(&mut self, d: u64) -> Result<Snapshot, String> {
        if let Some(e) = &self.error {
            return Err(format!("the history could not be written: {e}"));
        }
        let end = self.end_of(d);
        let key = self
            .keyframes
            .iter()
            .rev()
            .find(|k| k.offset < end && k.decision <= d)
            .copied()
            .ok_or_else(|| format!("decision {d} was not recorded"))?;
        let mut wm: BTreeMap<u64, Wme> = BTreeMap::new();
        let mut first = true;
        self.read_lines(key.offset, end, |v| {
            if first {
                first = false;
                if let Some(rows) = v.get("w").and_then(Value::as_array) {
                    for w in rows.iter().filter_map(wme_from_json) {
                        wm.insert(w.timetag, w);
                    }
                }
                return;
            }
            if let Some(w) = v.get("a").and_then(wme_from_json) {
                wm.insert(w.timetag, w);
            } else if let Some(w) = v.get("r").and_then(wme_from_json) {
                wm.remove(&w.timetag);
            }
        })?;
        Ok(Snapshot {
            decision: d,
            wmes: wm.into_values().collect(),
            stack: self.stack_at(d),
        })
    }

    /// The WMEs added (timetags) and removed during decision `d`.
    pub fn changes_in(&mut self, d: u64) -> Result<(Vec<u64>, Vec<Wme>), String> {
        let Some(start) = self.record(d).map(|r| r.offset) else {
            return Ok((Vec::new(), Vec::new()));
        };
        let end = self.end_of(d);
        let mut added: BTreeMap<u64, ()> = BTreeMap::new();
        let mut removed: BTreeMap<u64, Wme> = BTreeMap::new();
        self.read_lines(start, end, |v| {
            if let Some(w) = v.get("a").and_then(wme_from_json) {
                if removed.remove(&w.timetag).is_none() {
                    added.insert(w.timetag, ());
                }
            } else if let Some(w) = v.get("r").and_then(wme_from_json)
                && added.remove(&w.timetag).is_none()
            {
                removed.insert(w.timetag, w);
            }
        })?;
        Ok((added.into_keys().collect(), removed.into_values().collect()))
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.writer = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `==>S: S2 (state no-change)` → `state no-change`.
fn impasse_of(text: &str) -> String {
    text.rsplit_once('(')
        .map(|(_, r)| r.trim_end().trim_end_matches(')').to_owned())
        .unwrap_or_default()
}

fn to_wme(w: &WmeRef) -> Wme {
    Wme {
        timetag: w.timetag,
        id: w.id.clone(),
        attr: w.attr.clone(),
        value: w.value.clone(),
        acceptable: w.acceptable,
    }
}

fn wme_json(w: &Wme) -> Value {
    json!([w.timetag, w.id, w.attr, w.value, w.acceptable])
}

fn wme_from_json(v: &Value) -> Option<Wme> {
    let a = v.as_array()?;
    Some(Wme {
        timetag: a.first()?.as_u64()?,
        id: a.get(1)?.as_str()?.to_owned(),
        attr: a.get(2)?.as_str()?.to_owned(),
        value: a.get(3)?.as_str()?.to_owned(),
        acceptable: a.get(4).and_then(Value::as_bool).unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::TraceItem;

    fn wme_item(add: bool, t: u64, id: &str, attr: &str, value: &str) -> TraceItem {
        TraceItem {
            wme: Some(WmeRef {
                timetag: t,
                id: id.into(),
                attr: attr.into(),
                value: value.into(),
                acceptable: false,
            }),
            ..TraceItem::new(
                if add {
                    TraceKind::WmeAdd
                } else {
                    TraceKind::WmeRemove
                },
                "",
            )
        }
    }

    fn w(t: u64, id: &str, attr: &str, value: &str) -> Wme {
        Wme {
            timetag: t,
            id: id.into(),
            attr: attr.into(),
            value: value.into(),
            acceptable: false,
        }
    }

    #[test]
    fn parses_trace_settings() {
        let text = "Level 1\nOperator decisions and states .... on   -d, --decisions\nLevel 2\nPhases ..... off -p, --phases\nChunking warnings ... on -C, --chunk-warnings\nDefault rules ... off -D, --default\nUser rules ... on -u, --user\nChunks ... off -c, --chunks\nWME additions and removals ... off -w, --wmes\nPreferences ... off -r, --preferences\nWME Detail Level ... none --nowmes, --timetags, --fullwmes\n";
        let s = TraceSettings::parse(text).unwrap();
        assert!(s.decisions && s.user_rules && !s.phases && !s.wmes && !s.chunks);
        assert!(s.shows(TraceKind::Firing));
        assert!(!s.shows(TraceKind::WmeAdd));
        assert!(TraceSettings::parse("nothing here").is_none());
        assert_eq!(
            TraceSettings::LEVEL_1.command(),
            "trace -d -p remove -D remove -u remove -c remove -j remove -T remove -w remove -r remove"
        );
    }

    #[test]
    fn classifies_commands() {
        assert!(changes_trace_settings("watch 5"));
        assert!(changes_trace_settings("trace --wmes"));
        assert!(!changes_trace_settings("trace"));
        assert!(resets_agent("init-soar"));
        assert!(resets_agent("soar init"));
        assert!(!resets_agent("soar stop-phase"));
        assert!(is_read_only("print s1"));
        assert!(!is_read_only("sp {a (state <s>) --> (<s> ^b c)}"));
    }

    #[test]
    fn rebuilds_earlier_decisions() {
        let dir = std::env::temp_dir().join("soar-debugger-history-test");
        let mut h = History::new(&dir, "a/b");
        let base = Snapshot {
            decision: 0,
            wmes: vec![
                w(1, "S1", "io", "I1"),
                w(2, "I1", "output-link", "I3"),
                w(3, "I1", "input-link", "I2"),
            ],
            stack: vec![],
        };
        assert!(h.keyframe(&base));
        h.observe(&TraceItem::operator(1, 1, "O1", "init"), 0);
        h.observe(&TraceItem::firing("apply*init", false), 1);
        let seen = h.observe(&wme_item(true, 10, "S1", "count", "1"), 2);
        assert!(seen.contains(&Observed::Added(w(10, "S1", "count", "1"))));
        h.observe(&TraceItem::operator(2, 1, "O2", "count"), 3);
        let seen = h.observe(&wme_item(true, 11, "I3", "move", "M1"), 4);
        assert!(seen.iter().any(|o| matches!(o, Observed::Output(_))));
        h.observe(&wme_item(true, 12, "I2", "x", "5"), 4);
        h.observe(&wme_item(false, 10, "S1", "count", "1"), 4);
        h.observe(&wme_item(true, 13, "S1", "count", "2"), 4);
        h.observe(&TraceItem::state(3, 2, "S2", "state no-change"), 5);

        // Every firing is kept per rule, with its decision.
        assert_eq!(h.rule_firings("apply*init"), &[(1, 1, 1)]);
        assert!(h.rule_firings("never").is_empty());

        let at1 = h.snapshot_at(1).unwrap();
        assert_eq!(at1.wmes.len(), 4);
        assert!(at1.wmes.iter().any(|x| x.timetag == 10));
        let at2 = h.snapshot_at(2).unwrap();
        assert_eq!(
            at2.wmes.iter().map(|x| x.timetag).collect::<Vec<_>>(),
            vec![1, 2, 3, 11, 12, 13]
        );
        let (added, removed) = h.changes_in(2).unwrap();
        assert_eq!(added, vec![11, 12, 13]);
        assert_eq!(removed, vec![w(10, "S1", "count", "1")]);
        let rec = h.record(2).unwrap();
        assert_eq!(rec.outputs, vec!["move".to_owned()]);
        assert_eq!(h.records(1, 3).len(), 3);
        let stack = h.stack_at(3);
        assert_eq!(stack.len(), 2);
        // A state no-change under S1 means its operator is gone.
        assert!(stack[0].operator.is_none());
        assert_eq!(h.stack_at(2)[0].operator.as_ref().unwrap().name, "count");
        assert_eq!(stack[1].impasse.as_deref(), Some("state no-change"));

        // A stop that agrees with the recording is no gap; one that does
        // not is.
        let mut now = at2.clone();
        now.decision = 3;
        assert!(h.keyframe(&now));
        now.wmes.pop();
        assert!(!h.keyframe(&now));
        assert_eq!(h.gaps(), &[3]);
        assert!(h.snapshot_at(0).is_ok());

        // Changes in a cycle's input phase belong to the decision it leads to.
        h.observe(&TraceItem::phase("input"), 9);
        h.observe(&wme_item(true, 20, "I2", "y", "1"), 9);
        h.observe(&TraceItem::operator(4, 1, "O4", "count"), 10);
        assert_eq!(h.changes_in(4).unwrap().0, vec![20]);
        assert!(h.changes_in(3).unwrap().0.is_empty());
        assert_eq!(h.record(4).unwrap().trace_index, 10);
        let path = h.path().to_owned();
        assert!(path.exists());
        drop(h);
        assert!(!path.exists());
    }
}
