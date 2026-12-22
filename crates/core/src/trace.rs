//! The structured trace.
//!
//! Every trace line is a [`TraceRecord`]: a kind, its text, the decision and
//! goal depth it belongs to, and links to the rule, operator, state or WME
//! behind it. Records form a tree for folding: a decision owns what follows
//! it until the next decision, a substate owns its whole search, a phase owns
//! its firings and a firing owns the preferences it made. Views (filters and
//! folds) and searches read the records; they never change them.
//!
//! Stage 1 keeps the records in memory. Stage 4 moves them to an on-disk
//! event store behind the same interface.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// What a trace line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TraceKind {
    /// An operator selected in a decision.
    Decision,
    /// A new substate (an impasse).
    State,
    Phase,
    Subphase,
    Firing,
    Retraction,
    WmeAdd,
    WmeRemove,
    Preference,
    /// Output of `write` and other agent printing.
    Print,
    Message,
    Warning,
    Error,
    Learning,
    /// A command typed or sent by a client.
    Command,
    /// The output of a command.
    Output,
}

impl TraceKind {
    pub const ALL: [TraceKind; 16] = [
        TraceKind::Decision,
        TraceKind::State,
        TraceKind::Phase,
        TraceKind::Subphase,
        TraceKind::Firing,
        TraceKind::Retraction,
        TraceKind::WmeAdd,
        TraceKind::WmeRemove,
        TraceKind::Preference,
        TraceKind::Print,
        TraceKind::Message,
        TraceKind::Warning,
        TraceKind::Error,
        TraceKind::Learning,
        TraceKind::Command,
        TraceKind::Output,
    ];

    /// Whether lines of this kind can own other lines (and so be folded).
    pub fn is_header(self) -> bool {
        matches!(
            self,
            TraceKind::Decision
                | TraceKind::State
                | TraceKind::Phase
                | TraceKind::Subphase
                | TraceKind::Firing
                | TraceKind::Retraction
                | TraceKind::Command
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WmeRef {
    pub timetag: u64,
    pub id: String,
    pub attr: String,
    pub value: String,
    /// An acceptable preference (`+`) rather than a plain WME.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acceptable: bool,
}

/// One trace line as an adapter produces it, before it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TraceItem {
    pub kind: Option<TraceKind>,
    pub text: String,
    /// Decision count, for decisions and states.
    pub decision: Option<u64>,
    /// Goal depth (1 is the top state), where the kernel says.
    pub depth: Option<u32>,
    pub rule: Option<String>,
    pub operator: Option<OperatorRef>,
    pub state: Option<String>,
    pub wme: Option<WmeRef>,
    /// For states: whether the impasse is an operator no-change, which
    /// belongs under the operator that caused it.
    pub operator_no_change: bool,
}

impl TraceItem {
    pub fn new(kind: TraceKind, text: impl Into<String>) -> Self {
        Self {
            kind: Some(kind),
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn kind(&self) -> TraceKind {
        self.kind.unwrap_or(TraceKind::Message)
    }

    pub fn operator(decision: u64, depth: u32, id: &str, name: &str) -> Self {
        Self {
            decision: Some(decision),
            depth: Some(depth),
            operator: Some(OperatorRef {
                id: id.to_owned(),
                name: name.to_owned(),
            }),
            ..Self::new(TraceKind::Decision, format!("O: {id} ({name})"))
        }
    }

    pub fn state(decision: u64, depth: u32, id: &str, impasse: &str) -> Self {
        Self {
            decision: Some(decision),
            depth: Some(depth),
            state: Some(id.to_owned()),
            operator_no_change: impasse == "operator no-change",
            ..Self::new(TraceKind::State, format!("==>S: {id} ({impasse})"))
        }
    }

    pub fn phase(name: &str) -> Self {
        Self::new(
            TraceKind::Phase,
            format!("--- {} Phase ---", title_case(name)),
        )
    }

    pub fn firing(rule: &str, retracting: bool) -> Self {
        let (kind, verb) = if retracting {
            (TraceKind::Retraction, "Retracting")
        } else {
            (TraceKind::Firing, "Firing")
        };
        Self {
            rule: Some(rule.to_owned()),
            ..Self::new(kind, format!("{verb} {rule}"))
        }
    }
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// One stored trace line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceRecord {
    pub index: u64,
    pub kind: TraceKind,
    pub text: String,
    /// The decision this line belongs to: the latest decision line at or
    /// before it (0 before the first).
    pub decision: u64,
    /// Goal depth, 1 for the top state.
    pub depth: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<OperatorRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wme: Option<WmeRef>,
    /// The header that owns this line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// For headers: one past the last line they own. `None` while still open
    /// (the header owns everything up to the end of the trace so far).
    #[serde(skip)]
    end: Option<u64>,
    /// The agent was stepped back to before this line: what it shows was
    /// undone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub abandoned: bool,
}

impl TraceRecord {
    /// One past the last line this header owns, given the trace's length.
    pub fn end(&self, len: u64) -> u64 {
        if self.kind.is_header() {
            self.end.unwrap_or(len)
        } else {
            self.index + 1
        }
    }
}

/// Which lines a view folds by default. A line in `toggled` is the
/// opposite of its default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FoldSpec {
    pub decisions: bool,
    pub substates: bool,
    pub phases: bool,
    pub firings: bool,
    pub toggled: Vec<u64>,
}

/// A view of the trace: which kinds show, and what is folded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewSpec {
    /// Kinds to show; empty shows every kind.
    pub kinds: Vec<TraceKind>,
    pub fold: FoldSpec,
}

/// A line of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewRow {
    pub index: u64,
    /// Nesting level in the view, for indentation.
    pub level: u16,
    /// Lines hidden under this one because it is folded.
    pub hidden: u64,
}

/// How a search matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchBy {
    #[default]
    Text,
    Rule,
    Operator,
    Identifier,
}

/// The result of a search: the hit found and where it stands among all hits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// Record index of the hit, if any.
    pub index: Option<u64>,
    /// 1-based position of the hit among all hits.
    pub ordinal: u64,
    pub total: u64,
    /// Headers that own the hit, outermost first, so a client can unfold them.
    pub ancestors: Vec<u64>,
}

/// The trace of one agent.
#[derive(Debug, Default)]
pub struct TraceStore {
    records: Vec<TraceRecord>,
    /// Open headers, outermost first.
    open: Vec<u64>,
    decision: u64,
    depth: u32,
}

impl TraceStore {
    pub fn new() -> Self {
        Self {
            depth: 1,
            ..Self::default()
        }
    }

    pub fn len(&self) -> u64 {
        self.records.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn get(&self, index: u64) -> Option<&TraceRecord> {
        self.records.get(usize::try_from(index).ok()?)
    }

    pub fn current_decision(&self) -> u64 {
        self.decision
    }

    /// Marks the lines after `decision` as undone (the agent was stepped
    /// back to it), and counts from that decision again.
    pub fn abandon_after(&mut self, decision: u64) {
        for r in self.records.iter_mut().rev() {
            if r.abandoned {
                continue;
            }
            if r.decision <= decision {
                break;
            }
            r.abandoned = true;
        }
    }

    /// The latest trace line that created state `id`: its index and decision.
    pub fn state_start(&self, id: &str) -> Option<(u64, u64)> {
        self.records
            .iter()
            .rev()
            .find(|r| r.kind == TraceKind::State && r.state.as_deref() == Some(id))
            .map(|r| (r.index, r.decision))
    }

    fn rec(&self, index: u64) -> &TraceRecord {
        &self.records[index as usize]
    }

    fn close_top(&mut self) {
        if let Some(top) = self.open.pop() {
            let end = self.len();
            self.records[top as usize].end = Some(end);
        }
    }

    /// Closes open headers while `pred` holds for the innermost one.
    fn close_while(&mut self, pred: impl Fn(&TraceRecord) -> bool) {
        while let Some(&top) = self.open.last() {
            if pred(self.rec(top)) {
                self.close_top();
            } else {
                break;
            }
        }
    }

    /// Appends one item and returns its index. Text of several lines
    /// becomes one record per line (all but commands, which keep their
    /// text whole), so every record is one line of the view.
    pub fn push(&mut self, mut item: TraceItem) -> u64 {
        if item.kind() == TraceKind::Command || !item.text.contains('\n') {
            return self.push_one(item);
        }
        let text = std::mem::take(&mut item.text);
        let mut lines = text.trim_end_matches(['\n', '\r']).lines();
        let kind = item.kind();
        item.text = lines.next().unwrap_or("").to_owned();
        let first = self.push_one(item);
        for line in lines {
            self.push_one(TraceItem::new(kind, line));
        }
        first
    }

    fn push_one(&mut self, item: TraceItem) -> u64 {
        use TraceKind as K;
        let kind = item.kind();
        let depth = item.depth.unwrap_or(self.depth);

        // A firing owns only the preferences that follow it; a command owns
        // only its output (errors included).
        if kind != K::Preference {
            self.close_while(|r| matches!(r.kind, K::Firing | K::Retraction));
        }
        if !matches!(kind, K::Output | K::Error) {
            self.close_while(|r| r.kind == K::Command);
        }
        match kind {
            K::Command => {
                while !self.open.is_empty() {
                    self.close_top();
                }
            }
            K::Subphase => self.close_while(|r| r.kind == K::Subphase),
            K::Phase => self.close_while(|r| matches!(r.kind, K::Subphase | K::Phase)),
            K::Decision => {
                self.close_while(|r| matches!(r.kind, K::Subphase | K::Phase));
                self.close_while(|r| match r.kind {
                    K::Decision => r.depth >= depth,
                    K::State => r.depth > depth,
                    _ => false,
                });
            }
            K::State => {
                self.close_while(|r| matches!(r.kind, K::Subphase | K::Phase));
                let onc = item.operator_no_change;
                self.close_while(|r| match r.kind {
                    // An operator no-change belongs under its operator, one
                    // level up; other impasses belong under the state above.
                    K::Decision => r.depth >= depth || (r.depth + 1 == depth && !onc),
                    K::State => r.depth >= depth,
                    _ => false,
                });
            }
            _ => {}
        }

        if let Some(d) = item.decision {
            self.decision = d;
        }
        if item.depth.is_some() {
            self.depth = depth;
        }
        let index = self.len();
        self.records.push(TraceRecord {
            index,
            kind,
            text: item.text,
            decision: self.decision,
            depth,
            rule: item.rule,
            operator: item.operator,
            state: item.state,
            wme: item.wme,
            parent: self.open.last().copied(),
            end: None,
            abandoned: false,
        });
        if kind.is_header() {
            self.open.push(index);
        }
        index
    }

    /// Appends an item at the top level, closing every open header: for the
    /// result of a command that printed trace before it finished (a run).
    pub fn push_top(&mut self, item: TraceItem) -> u64 {
        while !self.open.is_empty() {
            self.close_top();
        }
        self.push(item)
    }

    /// Headers that own a line, outermost first.
    pub fn ancestors(&self, index: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut cur = self.get(index).and_then(|r| r.parent);
        while let Some(p) = cur {
            out.push(p);
            cur = self.rec(p).parent;
        }
        out.reverse();
        out
    }

    /// The headers among `ancestors` that `fold` folds.
    pub fn folded_ancestors(&self, ancestors: &[u64], fold: &FoldSpec) -> Vec<u64> {
        let toggled: HashSet<u64> = fold.toggled.iter().copied().collect();
        ancestors
            .iter()
            .copied()
            .filter(|&a| {
                self.get(a)
                    .is_some_and(|r| Self::is_folded(r, fold, &toggled))
            })
            .collect()
    }

    fn is_folded(record: &TraceRecord, fold: &FoldSpec, toggled: &HashSet<u64>) -> bool {
        use TraceKind as K;
        let default = match record.kind {
            K::Decision => fold.decisions,
            K::State => fold.substates,
            K::Phase | K::Subphase => fold.phases,
            K::Firing | K::Retraction => fold.firings,
            _ => false,
        };
        default != toggled.contains(&record.index)
    }

    /// The lines a view shows, in order.
    pub fn view(&self, spec: &ViewSpec) -> Vec<ViewRow> {
        let kinds: HashSet<TraceKind> = spec.kinds.iter().copied().collect();
        let toggled: HashSet<u64> = spec.fold.toggled.iter().copied().collect();
        let len = self.len();
        let mut rows = Vec::new();
        let mut ends: Vec<u64> = Vec::new();
        let mut i = 0;
        while i < len {
            while ends.last().is_some_and(|&e| e <= i) {
                ends.pop();
            }
            let r = self.rec(i);
            let visible = kinds.is_empty() || kinds.contains(&r.kind);
            if !visible {
                i += 1;
                continue;
            }
            let level = ends.len().min(u16::MAX as usize) as u16;
            if r.kind.is_header() {
                let end = r.end(len);
                if end > i + 1 && Self::is_folded(r, &spec.fold, &toggled) {
                    rows.push(ViewRow {
                        index: i,
                        level,
                        hidden: end - i - 1,
                    });
                    i = end;
                    continue;
                }
                ends.push(end);
            }
            rows.push(ViewRow {
                index: i,
                level,
                hidden: 0,
            });
            i += 1;
        }
        rows
    }

    fn matches(record: &TraceRecord, query: &str, by: SearchBy) -> bool {
        let q = query.to_lowercase();
        match by {
            SearchBy::Text => record.text.to_lowercase().contains(&q),
            SearchBy::Rule => record
                .rule
                .as_deref()
                .is_some_and(|r| r.to_lowercase().contains(&q)),
            SearchBy::Operator => record.operator.as_ref().is_some_and(|o| {
                o.name.to_lowercase().contains(&q) || o.id.eq_ignore_ascii_case(query)
            }),
            SearchBy::Identifier => {
                identifiers(&record.text).any(|id| id.eq_ignore_ascii_case(query))
            }
        }
    }

    /// Finds the next (or previous) line after (before) `from` that matches,
    /// among the kinds the view shows; folding does not hide hits. Wraps
    /// around at the ends.
    pub fn search(
        &self,
        query: &str,
        by: SearchBy,
        kinds: &[TraceKind],
        from: Option<u64>,
        backwards: bool,
    ) -> SearchResult {
        let kinds: HashSet<TraceKind> = kinds.iter().copied().collect();
        let hits: Vec<u64> = if query.is_empty() {
            Vec::new()
        } else {
            self.records
                .iter()
                .filter(|r| kinds.is_empty() || kinds.contains(&r.kind))
                .filter(|r| Self::matches(r, query, by))
                .map(|r| r.index)
                .collect()
        };
        let total = hits.len() as u64;
        if hits.is_empty() {
            return SearchResult {
                index: None,
                ordinal: 0,
                total,
                ancestors: Vec::new(),
            };
        }
        let pos = match (from, backwards) {
            (None, false) => 0,
            (None, true) => hits.len() - 1,
            (Some(f), false) => hits.partition_point(|&h| h <= f) % hits.len(),
            (Some(f), true) => hits
                .partition_point(|&h| h < f)
                .checked_sub(1)
                .unwrap_or(hits.len() - 1),
        };
        let index = hits[pos];
        SearchResult {
            index: Some(index),
            ordinal: pos as u64 + 1,
            total,
            ancestors: self.ancestors(index),
        }
    }

    /// The view as plain text, indented by level; folded lines say how many
    /// lines they hide.
    pub fn export(&self, rows: &[ViewRow]) -> String {
        let mut out = String::new();
        for row in rows {
            let r = self.rec(row.index);
            let indent = "  ".repeat(row.level as usize);
            let prefix = match r.kind {
                TraceKind::Decision | TraceKind::State => format!("{:>6}: ", r.decision),
                TraceKind::Command => "> ".to_owned(),
                _ => String::new(),
            };
            for (n, line) in r.text.lines().enumerate() {
                if n == 0 {
                    let _ = write!(out, "{indent}{prefix}{line}");
                } else {
                    let _ = write!(out, "\n{indent}{line}");
                }
            }
            if row.hidden > 0 {
                let _ = write!(out, "  [+{} lines]", row.hidden);
            }
            out.push('\n');
        }
        out
    }

    /// Identifiers mentioned in the last `window` lines, most recent first.
    pub fn recent_identifiers(&self, window: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for r in self.records.iter().rev().take(window) {
            for id in identifiers(&r.text) {
                if seen.insert(id.to_owned()) {
                    out.push(id.to_owned());
                }
            }
        }
        out
    }
}

/// Soar identifiers in a text: a letter followed by digits (`S1`, `O23`),
/// as a whole word.
pub fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '*' || c == '_'))
        .filter(|w| is_identifier(w))
}

pub fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase())
        && word.len() > 1
        && chars.all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use TraceKind as K;

    /// Decision 1 selects O1 in S1; decision 2 ties in S2; decision 3
    /// selects O4 in S2; decision 4 is an operator no-change under O4.
    fn sample() -> TraceStore {
        let mut t = TraceStore::new();
        t.push(TraceItem::phase("propose")); // 0
        t.push(TraceItem::firing("wj*propose*init", false)); // 1
        t.push(TraceItem::new(K::Preference, "(S1 ^operator O1 +)")); // 2
        t.push(TraceItem::operator(1, 1, "O1", "initialize")); // 3
        t.push(TraceItem::phase("apply")); // 4
        t.push(TraceItem::new(K::WmeAdd, "=>WM: (12: S1 ^jug J1)")); // 5
        t.push(TraceItem::state(2, 2, "S2", "operator tie")); // 6
        t.push(TraceItem::operator(3, 2, "O4", "evaluate-operator")); // 7
        t.push(TraceItem::state(4, 3, "S3", "operator no-change")); // 8
        t.push(TraceItem::new(K::Print, "hello")); // 9
        t.push(TraceItem::operator(5, 1, "O2", "fill")); // 10
        t
    }

    #[test]
    fn builds_the_fold_tree() {
        let t = sample();
        let parent = |i| t.get(i).unwrap().parent;
        assert_eq!(parent(0), None);
        assert_eq!(parent(1), Some(0), "firing under its phase");
        assert_eq!(parent(2), Some(1), "preference under its firing");
        assert_eq!(parent(3), None, "decision closes the phase");
        assert_eq!(parent(4), Some(3), "apply phase under its decision");
        assert_eq!(parent(5), Some(4));
        assert_eq!(
            parent(6),
            None,
            "a tie belongs under the state above, not O1"
        );
        assert_eq!(parent(7), Some(6), "O4 is selected in S2");
        assert_eq!(parent(8), Some(7), "an operator no-change belongs under O4");
        assert_eq!(parent(9), Some(8));
        assert_eq!(parent(10), None, "back at the top state");
        assert_eq!(t.get(9).unwrap().decision, 4);
        assert_eq!(t.get(9).unwrap().depth, 3);
        assert_eq!(t.ancestors(9), vec![6, 7, 8]);
    }

    #[test]
    fn marks_lines_undone_by_a_step_back() {
        let mut t = sample();
        t.abandon_after(3);
        let undone: Vec<u64> = (0..t.len())
            .filter(|&i| t.get(i).unwrap().abandoned)
            .collect();
        assert_eq!(undone, vec![8, 9, 10], "the lines of decisions 4 and 5");
        // What runs next is not undone, and an earlier mark stays.
        t.push(TraceItem::operator(4, 1, "O9", "again"));
        t.abandon_after(4);
        assert!(!t.get(11).unwrap().abandoned);
        assert!(t.get(10).unwrap().abandoned);
        let json = serde_json::to_value(t.get(0).unwrap()).unwrap();
        assert!(json.get("abandoned").is_none(), "only sent when set");
    }

    #[test]
    fn view_shows_everything_by_default() {
        let t = sample();
        let rows = t.view(&ViewSpec::default());
        assert_eq!(rows.len(), 11);
        assert_eq!(rows[9].level, 3);
    }

    #[test]
    fn folding_substates_hides_their_search() {
        let t = sample();
        let spec = ViewSpec {
            fold: FoldSpec {
                substates: true,
                ..FoldSpec::default()
            },
            ..ViewSpec::default()
        };
        let rows = t.view(&spec);
        let shown: Vec<u64> = rows.iter().map(|r| r.index).collect();
        assert_eq!(shown, vec![0, 1, 2, 3, 4, 5, 6, 10]);
        assert_eq!(rows[6].hidden, 3);

        // Unfolding S2 by hand shows O4, but S3 stays folded.
        let mut spec = spec;
        spec.fold.toggled.push(6);
        let shown: Vec<u64> = t.view(&spec).iter().map(|r| r.index).collect();
        assert_eq!(shown, vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 10]);
    }

    #[test]
    fn filters_by_kind() {
        let t = sample();
        let spec = ViewSpec {
            kinds: vec![K::Decision, K::State],
            ..ViewSpec::default()
        };
        let shown: Vec<u64> = t.view(&spec).iter().map(|r| r.index).collect();
        assert_eq!(shown, vec![3, 6, 7, 8, 10]);
    }

    #[test]
    fn searches_forward_backward_and_wraps() {
        let t = sample();
        let r = t.search("O4", SearchBy::Identifier, &[], None, false);
        assert_eq!((r.index, r.ordinal, r.total), (Some(7), 1, 1));

        let r = t.search("s1", SearchBy::Text, &[], Some(2), false);
        assert_eq!(r.index, Some(5));
        assert_eq!(r.total, 2);
        let r = t.search("s1", SearchBy::Text, &[], Some(5), false);
        assert_eq!(r.index, Some(2), "wraps to the first hit");
        let r = t.search("s1", SearchBy::Text, &[], Some(2), true);
        assert_eq!(r.index, Some(5), "wraps to the last hit");

        let r = t.search("init", SearchBy::Rule, &[], None, false);
        assert_eq!(r.index, Some(1));
        let r = t.search("fill", SearchBy::Operator, &[], None, false);
        assert_eq!((r.index, r.ancestors.len()), (Some(10), 0));
        let r = t.search("nothing", SearchBy::Text, &[], None, false);
        assert_eq!((r.index, r.total), (None, 0));
    }

    #[test]
    fn commands_own_their_output_and_close_everything() {
        let mut t = sample();
        let c = t.push(TraceItem::new(K::Command, "print s1"));
        let o = t.push(TraceItem::new(K::Output, "(S1 ^type state)"));
        assert_eq!(t.get(c).unwrap().parent, None);
        assert_eq!(t.get(o).unwrap().parent, Some(c));
        let p = t.push(TraceItem::phase("input"));
        assert_eq!(t.get(p).unwrap().parent, None);
    }

    #[test]
    fn splits_lines() {
        let mut t = TraceStore::new();
        let c = t.push(TraceItem::new(K::Command, "sp {a\n (state <s>)\n-->}"));
        let o = t.push(TraceItem::new(K::Output, "line 1\nline 2\n"));
        assert_eq!(t.len(), 3);
        assert_eq!(t.get(c).unwrap().text, "sp {a\n (state <s>)\n-->}");
        assert_eq!(t.get(o + 1).unwrap().text, "line 2");
        assert_eq!(t.get(o + 1).unwrap().parent, Some(c));
    }

    #[test]
    fn exports_the_view() {
        let t = sample();
        let spec = ViewSpec {
            kinds: vec![K::Decision, K::State],
            fold: FoldSpec {
                substates: true,
                ..FoldSpec::default()
            },
        };
        let text = t.export(&t.view(&spec));
        assert_eq!(
            text,
            "     1: O: O1 (initialize)\n     2: ==>S: S2 (operator tie)  [+3 lines]\n     5: O: O2 (fill)\n"
        );
    }

    #[test]
    fn finds_identifiers() {
        let ids: Vec<&str> = identifiers("(12: S1 ^operator O1 +) water-jug*S2 X").collect();
        assert_eq!(ids, vec!["S1", "O1"]);
        assert_eq!(sample().recent_identifiers(4), vec!["O2", "S3", "O4"]);
    }
}
