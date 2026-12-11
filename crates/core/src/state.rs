//! The agent's state as the state views show it: working memory with change
//! marks, the goal stack, operator preferences, WME support and the task
//! panel.
//!
//! Everything here is read through ordinary commands (`print -i`, `print
//! --stack`, `preferences --names`), so it works with any kernel adapter.
//! The parsers take the commands' text output, which Soar 9.6 and Soar-Lite
//! print in the same form.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// The command that prints all of working memory, with timetags. Printing
/// from the deepest state reaches its superstates, so it reaches every WME
/// connected to the goal stack; each identifier is printed once.
pub fn wm_command(bottom_state: &str) -> String {
    format!("print --internal --depth 100000 {bottom_state}")
}

/// The command that prints the goal stack.
pub const STACK_COMMAND: &str = "print --stack";

/// One working-memory element, or an acceptable preference (`+`), which
/// `print --internal` lists beside the WMEs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wme {
    pub timetag: u64,
    pub id: String,
    pub attr: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub acceptable: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Reads `(12: S1 ^io I1)` lines; other lines are skipped. Values may be
/// quoted with `|...|` and contain spaces.
pub fn parse_wmes(text: &str) -> Vec<Wme> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(w) = parse_wme_line(line.trim())
            && seen.insert(w.timetag)
        {
            out.push(w);
        }
    }
    out
}

pub(crate) fn parse_wme_line(line: &str) -> Option<Wme> {
    let inner = line.strip_prefix('(')?.strip_suffix(')')?;
    let (tag, rest) = inner.split_once(':')?;
    let timetag = tag.trim().parse().ok()?;
    let rest = rest.trim_start();
    let (id, rest) = rest.split_once(' ')?;
    let rest = rest.trim_start().strip_prefix('^')?;
    let (attr, rest) = take_symbol(rest)?;
    let rest = rest.trim();
    let (value, acceptable) = match rest.strip_suffix(" +") {
        Some(v) => (v.trim_end(), true),
        None => (rest, false),
    };
    if value.is_empty() {
        return None;
    }
    Some(Wme {
        timetag,
        id: id.to_owned(),
        attr: attr.to_owned(),
        value: value.to_owned(),
        acceptable,
    })
}

/// Splits off one symbol, which may be `|quoted with spaces|`.
fn take_symbol(s: &str) -> Option<(&str, &str)> {
    if let Some(body) = s.strip_prefix('|') {
        let end = body.find('|')? + 2;
        Some((&s[..end], &s[end..]))
    } else {
        let end = s.find(' ').unwrap_or(s.len());
        (end > 0).then(|| (&s[..end], &s[end..]))
    }
}

/// Whether a symbol is an identifier such as `S1` or `O12`.
pub fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && s.len() > 1
        && chars.all(|c| c.is_ascii_digit())
}

/// One state in the goal stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalState {
    pub id: String,
    /// 1 for the top state.
    pub depth: u32,
    /// For example "operator tie" or "state no-change"; none for the top state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impasse: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<SelectedOperator>,
    /// The decision where the state was created, from the trace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_decision: Option<u64>,
    /// Its line in the trace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_index: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedOperator {
    pub id: String,
    pub name: String,
}

/// Reads `print --stack` output:
///
/// ```text
///       : ==>S: S1
///       :    ==>S: S2 (operator tie)
///       :       O: O5 (evaluate-operator)
/// ```
pub fn parse_stack(text: &str) -> Vec<GoalState> {
    let mut stack: Vec<GoalState> = Vec::new();
    for line in text.lines() {
        let line = line.trim_start().trim_start_matches(':').trim();
        if let Some(rest) = line.strip_prefix("==>S:") {
            let rest = rest.trim();
            let (id, impasse) = split_paren(rest);
            stack.push(GoalState {
                id: id.to_owned(),
                depth: stack.len() as u32 + 1,
                impasse: impasse.map(str::to_owned),
                operator: None,
                start_decision: None,
                trace_index: None,
            });
        } else if let Some(rest) = line.strip_prefix("O:")
            && let Some(state) = stack.last_mut()
        {
            let (id, name) = split_paren(rest.trim());
            state.operator = Some(SelectedOperator {
                id: id.to_owned(),
                name: name.unwrap_or("").to_owned(),
            });
        }
    }
    stack
}

/// `S2 (operator tie)` → (`S2`, `operator tie`).
fn split_paren(s: &str) -> (&str, Option<&str>) {
    match s.split_once(" (") {
        Some((id, rest)) => (id.trim(), Some(rest.trim_end().trim_end_matches(')'))),
        None => (s.trim(), None),
    }
}

/// Working memory at one stop.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub decision: u64,
    pub wmes: Vec<Wme>,
    pub stack: Vec<GoalState>,
}

/// Working memory with what changed since the stop before it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WmView {
    pub decision: u64,
    /// The decision of the snapshot that changes are measured from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    pub stack: Vec<GoalState>,
    pub wmes: Vec<Wme>,
    /// Timetags of WMEs added since `since`.
    pub added: Vec<u64>,
    /// WMEs that were there at `since` and are gone now.
    pub removed: Vec<Wme>,
}

impl WmView {
    pub fn new(current: &Snapshot, previous: Option<&Snapshot>) -> Self {
        let (added, removed) = match previous {
            Some(prev) => {
                let old: HashSet<u64> = prev.wmes.iter().map(|w| w.timetag).collect();
                let new: HashSet<u64> = current.wmes.iter().map(|w| w.timetag).collect();
                (
                    current
                        .wmes
                        .iter()
                        .filter(|w| !old.contains(&w.timetag))
                        .map(|w| w.timetag)
                        .collect(),
                    prev.wmes
                        .iter()
                        .filter(|w| !new.contains(&w.timetag))
                        .cloned()
                        .collect(),
                )
            }
            None => (Vec::new(), Vec::new()),
        };
        Self {
            decision: current.decision,
            since: previous.map(|p| p.decision),
            stack: current.stack.clone(),
            wmes: current.wmes.clone(),
            added,
            removed,
        }
    }
}

/// One preference for an operator, from `preferences <state> operator --names`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preference {
    /// The section it was listed in: `acceptables`, `rejects`, `betters`,
    /// `unary indifferents`, `numeric indifferents`, ...
    pub kind: String,
    /// The rest of the line after the candidate: `+`, `> O3 (fill)`, `= 0.5`.
    pub value: String,
    /// `O` or `I`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// For a binary preference, the other operator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

/// A candidate operator and every preference that names it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub preferences: Vec<Preference>,
    /// From "selection probabilities", when Soar printed them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
    /// The numeric value used for selection, when printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numeric_value: Option<f64>,
}

/// Reads `preferences <state> operator --names`. Candidates are in the order
/// Soar first lists them.
pub fn parse_operator_preferences(text: &str) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut section = String::new();
    let mut last: Option<(usize, Option<usize>)> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.starts_with("Preferences for") {
            continue;
        }
        if !line.starts_with(' ') && line.ends_with(':') {
            section = line.trim_end_matches(':').trim().to_owned();
            last = None;
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(rule) = trimmed.strip_prefix("From ") {
            if let Some((c, Some(p))) = last {
                candidates[c].preferences[p].rule = Some(rule.trim().to_owned());
            }
            continue;
        }
        // `O2 (fill) +  :I  [level 3]` or `O2 (fill) > O3 (fill) :I`
        let Some((id, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        if !is_identifier(id) {
            continue;
        }
        let rest = rest.trim_start();
        let (name, rest) = match rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
            Some((name, rest)) => (name.to_owned(), rest),
            None => (String::new(), rest),
        };
        let (value, support) = split_support(rest);
        let c = match candidates.iter().position(|c| c.id == id) {
            Some(c) => c,
            None => {
                candidates.push(Candidate {
                    id: id.to_owned(),
                    name: name.clone(),
                    preferences: Vec::new(),
                    probability: None,
                    numeric_value: None,
                });
                candidates.len() - 1
            }
        };
        if candidates[c].name.is_empty() {
            candidates[c].name = name;
        }
        if section == "selection probabilities" {
            // `O5 (evaluate-operator) +  = 0. :I (50.00%)`
            if let Some(pct) = rest
                .rsplit_once('(')
                .and_then(|(_, p)| p.trim_end_matches(')').trim_end_matches('%').parse().ok())
            {
                candidates[c].probability = Some(pct);
            }
            if let Some(v) = value
                .split_once('=')
                .and_then(|(_, v)| v.trim().trim_end_matches('.').parse().ok())
            {
                candidates[c].numeric_value = Some(v);
            }
            last = Some((c, None));
            continue;
        }
        let other = value
            .split_whitespace()
            .nth(1)
            .filter(|w| is_identifier(w))
            .map(str::to_owned);
        candidates[c].preferences.push(Preference {
            kind: section.clone(),
            value: value.clone(),
            support,
            rule: None,
            other,
        });
        last = Some((c, Some(candidates[c].preferences.len() - 1)));
    }
    candidates
}

/// `+  :I  [level 3]` → (`+`, `I`).
fn split_support(rest: &str) -> (String, Option<String>) {
    match rest.split_once(" :") {
        Some((value, after)) => {
            let support = after
                .trim_start()
                .chars()
                .next()
                .filter(|c| matches!(c, 'O' | 'I'))
                .map(String::from);
            (value.trim().to_owned(), support)
        }
        None => (rest.trim().to_owned(), None),
    }
}

/// Support of one WME: `(S1 ^jug I4)  :O` from `preferences S1 jug --names`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WmeSupport {
    pub id: String,
    pub attr: String,
    pub value: String,
    /// `O` or `I`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

pub fn parse_wme_support(text: &str) -> Vec<WmeSupport> {
    let mut out: Vec<WmeSupport> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rule) = t.strip_prefix("From ") {
            if let Some(last) = out.last_mut()
                && last.rule.is_none()
            {
                last.rule = Some(rule.trim().to_owned());
            }
            continue;
        }
        let Some(inner) = t.strip_prefix('(') else {
            continue;
        };
        let Some((wme, after)) = inner.split_once(')') else {
            continue;
        };
        let Some((id, rest)) = wme.split_once(' ') else {
            continue;
        };
        let Some((attr, value)) = rest.trim().strip_prefix('^').and_then(take_symbol) else {
            continue;
        };
        let (_, support) = split_support(after);
        out.push(WmeSupport {
            id: id.to_owned(),
            attr: attr.to_owned(),
            value: value.trim().to_owned(),
            support,
            rule: None,
        });
    }
    out
}

// ---- Task panel ----

/// What the task panel shows, read from a conventions file (JSON). The
/// default follows the Soar library's conventions as far as they are known;
/// the library's own conventions file replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPanelConfig {
    pub sections: Vec<TaskSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSection {
    pub label: String,
    /// Attribute path from a state, such as `desired` or
    /// `io.output-link.error`.
    pub path: String,
    /// `top` for the top state only, `all` for every state in the stack.
    #[serde(default = "default_scope")]
    pub scope: String,
    /// Attributes that mark an item, such as `achieved` or `standing`; an
    /// item with the attribute shows the mark's label.
    #[serde(default)]
    pub marks: Vec<TaskMark>,
}

fn default_scope() -> String {
    "all".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskMark {
    pub attribute: String,
    pub label: String,
}

impl Default for TaskPanelConfig {
    fn default() -> Self {
        let mark = |a: &str| TaskMark {
            attribute: a.to_owned(),
            label: a.to_owned(),
        };
        let section = |label: &str, path: &str, scope: &str, marks: Vec<TaskMark>| TaskSection {
            label: label.to_owned(),
            path: path.to_owned(),
            scope: scope.to_owned(),
            marks,
        };
        Self {
            sections: vec![
                section(
                    "Desireds",
                    "desired",
                    "all",
                    vec![mark("achieved"), mark("standing")],
                ),
                section("Rejected operators", "rejected-operator", "all", vec![]),
                section("Failed operators", "failed-operator", "all", vec![]),
                section("Output errors", "io.output-link.error", "top", vec![]),
                section("Stuck waits", "stuck-wait-count", "all", vec![]),
            ],
        }
    }
}

/// One item the task panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskItem {
    pub state: String,
    /// The value reached by the path: an identifier or a constant.
    pub value: String,
    /// The item's own attributes in one line: `^jug K1 ^contents 1`.
    pub summary: String,
    pub marks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSectionView {
    pub label: String,
    pub items: Vec<TaskItem>,
}

/// Fills the task panel from working memory.
pub fn task_panel(
    config: &TaskPanelConfig,
    wmes: &[Wme],
    stack: &[GoalState],
) -> Vec<TaskSectionView> {
    let mut by_id: HashMap<&str, Vec<&Wme>> = HashMap::new();
    for w in wmes.iter().filter(|w| !w.acceptable) {
        by_id.entry(w.id.as_str()).or_default().push(w);
    }
    let follow = |from: &str, path: &str| -> Vec<String> {
        let mut at = vec![from.to_owned()];
        for attr in path.split('.') {
            at = at
                .iter()
                .flat_map(|id| by_id.get(id.as_str()).into_iter().flatten())
                .filter(|w| w.attr == attr)
                .map(|w| w.value.clone())
                .collect();
        }
        at
    };
    config
        .sections
        .iter()
        .map(|s| {
            let states: Vec<&GoalState> = if s.scope == "top" {
                stack.iter().take(1).collect()
            } else {
                stack.iter().collect()
            };
            let mut items = Vec::new();
            for st in states {
                for value in follow(&st.id, &s.path) {
                    let own = by_id.get(value.as_str());
                    let summary = own
                        .map(|ws| {
                            let mut ws: Vec<&&Wme> = ws.iter().collect();
                            ws.sort_by(|a, b| a.attr.cmp(&b.attr));
                            ws.iter()
                                .map(|w| format!("^{} {}", w.attr, w.value))
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let marks = s
                        .marks
                        .iter()
                        .filter(|m| own.is_some_and(|ws| ws.iter().any(|w| w.attr == m.attribute)))
                        .map(|m| m.label.clone())
                        .collect();
                    items.push(TaskItem {
                        state: st.id.clone(),
                        value,
                        summary,
                        marks,
                    });
                }
            }
            TaskSectionView {
                label: s.label.clone(),
                items,
            }
        })
        .collect()
}

/// Children of an identifier, for DAP `variables`: attribute, value and
/// timetag, sorted by attribute then timetag.
pub fn children<'a>(wmes: &'a [Wme], id: &str) -> Vec<&'a Wme> {
    let mut out: Vec<&Wme> = wmes.iter().filter(|w| w.id == id).collect();
    out.sort_by(|a, b| a.attr.cmp(&b.attr).then(a.timetag.cmp(&b.timetag)));
    out
}

/// Numbers identifiers for DAP `variablesReference`s, which must be integers.
#[derive(Debug, Default)]
pub struct IdNumbers {
    by_id: BTreeMap<String, i64>,
    by_number: Vec<String>,
}

impl IdNumbers {
    pub fn number(&mut self, id: &str) -> i64 {
        if let Some(n) = self.by_id.get(id) {
            return *n;
        }
        self.by_number.push(id.to_owned());
        let n = self.by_number.len() as i64;
        self.by_id.insert(id.to_owned(), n);
        n
    }

    pub fn id(&self, number: i64) -> Option<&str> {
        usize::try_from(number - 1)
            .ok()
            .and_then(|i| self.by_number.get(i))
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WM: &str = "(21: S1 ^desired D1)\n(41: S1 ^operator O3 +)\n(1: S1 ^type state)\n  (22: D1 ^jug K1)\n    (28: K1 ^contents 1)\n(30: S1 ^name |water jug|)\n(21: S1 ^desired D1)\n";

    #[test]
    fn parses_wmes_once_each() {
        let w = parse_wmes(WM);
        assert_eq!(w.len(), 6);
        assert_eq!(w[1].attr, "operator");
        assert!(w[1].acceptable);
        assert_eq!(w[4].id, "K1");
        assert_eq!(w[5].value, "|water jug|");
    }

    #[test]
    fn parses_the_goal_stack() {
        let s = parse_stack(
            "      : ==>S: S1 \n      :    ==>S: S2 (operator tie)\n      :       O: O5 (evaluate-operator)\n      :       ==>S: S3 (operator no-change)\n      :          O: C7 (fill)\n",
        );
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].impasse, None);
        assert_eq!(s[1].impasse.as_deref(), Some("operator tie"));
        assert_eq!(s[1].operator.as_ref().unwrap().name, "evaluate-operator");
        assert_eq!(s[2].depth, 3);
        assert_eq!(s[2].operator.as_ref().unwrap().id, "C7");
    }

    const PREFS: &str = "\nPreferences for S3 ^operator:\n\nacceptables:\n  O6 (fill) +  :I  [level 3] \n    From water-jug*propose*fill\n\n  C7 (fill) +  :I  [level 3] \n    From evaluate-operator*propose*look-ahead\n\n\nrejects:\n  O6 (fill) -  :I  [level 3] \n    From evaluate-operator*propose*look-ahead*reject-all-others\n\nbetters:\n  C7 (fill) > O6 (fill)  :O \n    From some*rule\n\nselection probabilities:\n  C7 (fill) +  = 0. :I (100.00%)\n    From evaluate-operator*propose*look-ahead\n";

    #[test]
    fn parses_operator_preferences() {
        let c = parse_operator_preferences(PREFS);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].id, "O6");
        assert_eq!(c[0].preferences.len(), 2);
        assert_eq!(c[0].preferences[1].kind, "rejects");
        assert_eq!(c[0].preferences[1].value, "-");
        assert_eq!(
            c[0].preferences[1].rule.as_deref(),
            Some("evaluate-operator*propose*look-ahead*reject-all-others")
        );
        assert_eq!(c[1].probability, Some(100.0));
        assert_eq!(c[1].numeric_value, Some(0.0));
        let better = &c[1].preferences[1];
        assert_eq!(better.kind, "betters");
        assert_eq!(better.other.as_deref(), Some("O6"));
        assert_eq!(better.support.as_deref(), Some("O"));
    }

    #[test]
    fn parses_wme_support() {
        let s = parse_wme_support(
            "\nPreferences for S1 ^jug:\n\nacceptables:\n  (S1 ^jug I4)  :O \n    From water-jug*apply*init\n\n  (S1 ^jug J1)  :I \n",
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].value, "I4");
        assert_eq!(s[0].support.as_deref(), Some("O"));
        assert_eq!(s[0].rule.as_deref(), Some("water-jug*apply*init"));
        assert_eq!(s[1].support.as_deref(), Some("I"));
        assert_eq!(s[1].rule, None);
    }

    #[test]
    fn diffs_snapshots() {
        let old = Snapshot {
            decision: 3,
            wmes: parse_wmes("(1: S1 ^a 1)\n(2: S1 ^b 2)\n"),
            stack: vec![],
        };
        let new = Snapshot {
            decision: 4,
            wmes: parse_wmes("(1: S1 ^a 1)\n(3: S1 ^b 3)\n"),
            stack: vec![],
        };
        let v = WmView::new(&new, Some(&old));
        assert_eq!(v.added, vec![3]);
        assert_eq!(v.removed.len(), 1);
        assert_eq!(v.removed[0].timetag, 2);
        assert_eq!(v.since, Some(3));
    }

    #[test]
    fn fills_the_task_panel() {
        let wmes = parse_wmes(
            "(1: S1 ^desired D1)\n(2: D1 ^jug K1)\n(3: D1 ^achieved yes)\n(4: S2 ^desired D2)\n(5: D2 ^x 1)\n(6: S1 ^io I1)\n(7: I1 ^output-link I3)\n(8: I3 ^error bad-command)\n",
        );
        let stack = parse_stack("==>S: S1\n  ==>S: S2 (state no-change)\n");
        let panel = task_panel(&TaskPanelConfig::default(), &wmes, &stack);
        assert_eq!(panel[0].label, "Desireds");
        assert_eq!(panel[0].items.len(), 2);
        assert_eq!(panel[0].items[0].marks, vec!["achieved"]);
        assert_eq!(panel[0].items[0].summary, "^achieved yes ^jug K1");
        assert!(panel[0].items[1].marks.is_empty());
        assert_eq!(panel[3].items[0].value, "bad-command");
    }

    #[test]
    fn task_panel_config_reads_json() {
        let c: TaskPanelConfig = serde_json::from_str(
            r#"{"sections":[{"label":"Goals","path":"goal","marks":[{"attribute":"done","label":"done"}]}]}"#,
        )
        .unwrap();
        assert_eq!(c.sections[0].scope, "all");
    }

    #[test]
    fn numbers_identifiers() {
        let mut n = IdNumbers::default();
        assert_eq!(n.number("S1"), 1);
        assert_eq!(n.number("O2"), 2);
        assert_eq!(n.number("S1"), 1);
        assert_eq!(n.id(2), Some("O2"));
        assert_eq!(n.id(0), None);
    }
}
