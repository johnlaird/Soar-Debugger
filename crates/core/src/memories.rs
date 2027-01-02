//! Long-term memories, learning and statistics (stage 5): parsers for the
//! kernel's `smem`, `epmem`, `rl`, `chunk`, `explain` and `stats` output.
//!
//! Each module's view appears only when the kernel has the module: a
//! command the kernel does not know fails, and the module is then absent
//! (Soar-Rust before 0.1.0, for example, has no `explain`).

use serde::{Deserialize, Serialize};

/// One identifier of a printed structure: an LTI from `print @`, or an
/// identifier of an episode from `epmem --print`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: String,
    /// `(attr, value)` pairs, in printed order.
    pub wmes: Vec<(String, String)>,
    /// Activation of an LTI (`[+0.000]`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activation: Option<f64>,
}

/// Splits a printed structure into tokens; `|a b|` stays one token.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in text.chars() {
        if quoted {
            cur.push(c);
            if c == '|' {
                quoted = false;
            }
        } else if c == '|' {
            cur.push(c);
            quoted = true;
        } else if c.is_whitespace() || c == '(' || c == ')' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if c != ' ' && !c.is_whitespace() {
                out.push(c.to_string());
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Parses `(id ^attr value ...)` groups, which may wrap over lines. Lines
/// outside parentheses (headers, `SMem|` messages) are skipped. An
/// attribute followed by several values (`^operator* <o1> <o2>`) gives
/// one pair per value.
pub fn parse_nodes(text: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut depth = 0;
    let mut group: Vec<String> = Vec::new();
    for tok in tokens(text) {
        match tok.as_str() {
            "(" => {
                depth += 1;
                if depth == 1 {
                    group.clear();
                } else {
                    group.push(tok);
                }
            }
            ")" => {
                depth -= 1;
                if depth == 0 {
                    if let Some(n) = node_of(&group) {
                        nodes.push(n);
                    }
                } else if depth > 0 {
                    group.push(tok);
                } else {
                    depth = 0;
                }
            }
            _ if depth > 0 => group.push(tok),
            _ => {}
        }
    }
    nodes
}

fn node_of(group: &[String]) -> Option<Node> {
    let (id, rest) = group.split_first()?;
    let mut node = Node {
        id: id.clone(),
        wmes: Vec::new(),
        activation: None,
    };
    let mut attr: Option<String> = None;
    let mut i = 0;
    while i < rest.len() {
        let t = &rest[i];
        if let Some(a) = t.strip_prefix('^') {
            attr = Some(a.to_owned());
        } else if t.starts_with('[') && t.ends_with(']') {
            node.activation = t[1..t.len() - 1].parse().ok();
        } else if t == "(" {
            // An LTI shown beside a short-term identifier: `L3 (@2)`.
            if let Some(lti) = rest.get(i + 1) {
                if let Some((_, v)) = node.wmes.last_mut() {
                    v.push_str(&format!(" ({lti})"));
                }
                i += 2;
            }
        } else if let Some(a) = &attr {
            node.wmes.push((a.clone(), t.clone()));
        }
        i += 1;
    }
    Some(node)
}

/// `label   value` rows of a summary table (`smem`, `smem --stats`,
/// `epmem --stats`, `chunk`, `explain stats`): label and value are split
/// at a run of two or more spaces or at a colon followed by spaces. Rules
/// (`====`, `----`) and blank lines are skipped.
pub fn parse_table(text: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.chars().all(|c| matches!(c, '=' | '-' | ' ')) {
            continue;
        }
        let split = t
            .find("  ")
            .map(|i| (&t[..i], &t[i..]))
            .or_else(|| t.split_once(": "));
        if let Some((label, value)) = split {
            let label = label.trim().trim_end_matches(':').trim();
            let value = value.trim();
            if !label.is_empty() && !value.is_empty() {
                rows.push((label.to_owned(), value.to_owned()));
            }
        }
    }
    rows
}

/// The value of a row of a summary table, by its label (case ignored).
pub fn table_value<'a>(rows: &'a [(String, String)], label: &str) -> Option<&'a str> {
    rows.iter()
        .find(|(l, _)| l.eq_ignore_ascii_case(label))
        .map(|(_, v)| v.split_whitespace().next().unwrap_or(""))
}

/// One RL rule's numeric preference, from `print --rl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlValue {
    pub rule: String,
    pub value: f64,
    pub updates: u64,
}

/// Parses `print --rl`, one rule per line (see [`rl_line`]).
pub fn parse_rl(text: &str) -> Vec<RlValue> {
    text.lines().filter_map(rl_line).collect()
}

/// An RL rule as the kernel lists it: `name [beta h] updates value`. With
/// `decide confidence` on, Soar-Rust adds its evidence after the value:
/// `count 20 variance 0.16 simulated 0`.
pub fn rl_line(line: &str) -> Option<RlValue> {
    let (rule, rest) = line.trim().split_once(char::is_whitespace)?;
    let numbers = rest
        .split_whitespace()
        .take_while(|w| *w != "count")
        .map(|w| w.parse::<f64>().ok())
        .collect::<Option<Vec<f64>>>()?;
    let [.., updates, value] = numbers[..] else {
        return None;
    };
    Some(RlValue {
        rule: rule.to_owned(),
        value,
        updates: updates as u64,
    })
}

/// Chunks and justifications the explainer recorded, from
/// `explain list-chunks` (`name (c 1)`) and `explain list-justifications`.
pub fn parse_explained(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let t = l.trim();
            let (name, rest) = t.split_once(' ')?;
            (rest.trim_start().starts_with("(c ") || rest.trim_start().starts_with("(j "))
                .then(|| name.to_owned())
        })
        .collect()
}

/// Time per phase, in seconds, from the `Kernel:` row of `stats`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseTimes {
    pub input: f64,
    pub propose: f64,
    pub decide: f64,
    pub apply: f64,
    pub output: f64,
}

/// What `stats` reports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub decisions: u64,
    pub elaborations: u64,
    pub firings: u64,
    pub wme_changes: u64,
    pub wme_additions: u64,
    pub wme_removals: u64,
    pub wm_current: u64,
    pub wm_mean: f64,
    pub wm_max: u64,
    /// Kernel CPU time, in seconds.
    pub kernel_time: f64,
    pub total_time: f64,
    pub phases: PhaseTimes,
    pub productions: u64,
    pub default_rules: u64,
    pub user_rules: u64,
    pub chunks: u64,
    pub justifications: u64,
}

/// The number before `word` in `line` (`23 decisions` → 23).
fn number_before(line: &str, word: &str) -> Option<f64> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let i = words
        .iter()
        .position(|w| w.trim_matches(&[',', '(', ')'][..]) == word)?;
    words
        .get(i.checked_sub(1)?)?
        .trim_matches(&[',', '('][..])
        .parse()
        .ok()
}

/// Parses `stats`. Fields the output lacks stay 0.
pub fn parse_stats(text: &str) -> Stats {
    let mut s = Stats::default();
    for line in text.lines() {
        let t = line.trim();
        let n = |w| number_before(t, w).unwrap_or(0.0);
        if t.contains(" productions (") {
            s.productions = n("productions") as u64;
            s.default_rules = n("default") as u64;
            s.user_rules = n("user") as u64;
            s.chunks = n("chunks") as u64;
        } else if t.starts_with("+ ") && t.contains("justifications") {
            s.justifications = n("justifications") as u64;
        } else if t.starts_with("Kernel:") {
            let v: Vec<f64> = t
                .split_whitespace()
                .skip(1)
                .filter_map(|w| w.parse().ok())
                .collect();
            if v.len() >= 5 {
                s.phases = PhaseTimes {
                    input: v[0],
                    propose: v[1],
                    decide: v[2],
                    apply: v[3],
                    output: v[4],
                };
            }
        } else if t.starts_with("Kernel CPU Time:") {
            s.kernel_time = n("sec.");
        } else if t.starts_with("Total  CPU Time:") || t.starts_with("Total CPU Time:") {
            s.total_time = n("sec.");
        } else if t.contains(" decisions (") || t.ends_with(" decisions") {
            s.decisions = n("decisions") as u64;
        } else if t.contains(" elaboration cycles") && !t.contains("inner") && !t.contains("p-elab")
        {
            s.elaborations = n("elaboration") as u64;
        } else if t.contains(" production firings") {
            s.firings = n("production") as u64;
        } else if t.contains(" wme changes") {
            s.wme_changes = n("wme") as u64;
            s.wme_additions = n("additions") as u64;
            s.wme_removals = n("removals") as u64;
        } else if t.starts_with("WM size:") {
            s.wm_current = n("current") as u64;
            s.wm_mean = n("mean");
            s.wm_max = n("maximum") as u64;
        }
    }
    s
}

/// A saved summary of a run, comparable across runs and library versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub agent: String,
    /// Seconds since 1970.
    pub saved_at: u64,
    /// What the user called the run (a library version, say).
    #[serde(default)]
    pub label: String,
    /// The rule files sourced, as the kernel reports them.
    #[serde(default)]
    pub sources: Vec<String>,
    pub stats: Stats,
    /// `halted`, `interrupted`, `stopped`, `error` or `running`.
    pub outcome: String,
    /// The text of the last run's result, or of an error it reported.
    #[serde(default)]
    pub reason: String,
    /// The most-fired rules, most first.
    #[serde(default)]
    pub top_rules: Vec<(String, u64)>,
    #[serde(default)]
    pub chunks_learned: u64,
}

/// The bytes held by the rete's token memory pool, from `stats -m`: the
/// `token` row's Total Bytes. (Release builds of Soar count a pool's
/// blocks, not its items, so this grows in whole blocks.)
pub fn parse_token_bytes(text: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let words: Vec<&str> = l.split_whitespace().collect();
        (words.first() == Some(&"token") && words.len() >= 5)
            .then(|| words.last()?.parse().ok())
            .flatten()
    })
}

/// Each decision's live rete tokens from `stats --cycle-csv`, as
/// `(decision, tokens)`, where the kernel's per-cycle table has a `tokens`
/// column (Soar-Rust; CSoar's has none). `None` when there is no such column,
/// as when tracking is off (the kernel then prints nothing).
pub fn parse_cycle_tokens(text: &str) -> Option<Vec<(u64, u64)>> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let header: Vec<&str> = lines.next()?.split(',').map(str::trim).collect();
    let dc = header.iter().position(|h| *h == "dc")?;
    let tokens = header.iter().position(|h| *h == "tokens")?;
    Some(
        lines
            .filter_map(|l| {
                let cells: Vec<&str> = l.split(',').map(str::trim).collect();
                Some((
                    cells.get(dc)?.parse().ok()?,
                    cells.get(tokens)?.parse().ok()?,
                ))
            })
            .collect(),
    )
}

/// The outcome of a run from its result text.
pub fn run_outcome(text: &str, is_error: bool) -> &'static str {
    let t = text.to_ascii_lowercase();
    if is_error {
        "error"
    } else if t.contains("halted") {
        "halted"
    } else if t.contains("interrupted") || t.contains("stopped") {
        "interrupted"
    } else {
        "stopped"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tokens_per_decision_from_cycle_csv() {
        let text = "dc,time,wm_changes,firing_count,tokens\n1,12,5,3,40\n2,9,2,1,44\n";
        assert_eq!(parse_cycle_tokens(text), Some(vec![(1, 40), (2, 44)]));
        assert_eq!(
            parse_cycle_tokens("dc,time,wm_changes,firing_count,tokens\n"),
            Some(vec![])
        );
        // CSoar's table has no tokens column; tracking off prints nothing.
        assert_eq!(
            parse_cycle_tokens("dc,time,wm_changes,firing_count\n1,2,3,4\n"),
            None
        );
        assert_eq!(parse_cycle_tokens(""), None);
    }

    #[test]
    fn reads_token_memory_from_stats_m() {
        let text = "Pool Name        Item Size  Itm/Blk  Blocks  Total Bytes\n\
                    ---------------  ---------  -------  ------  -----------\n\
                    \x20     right mem         64      511       1        32704\n\
                    \x20         token        112      292       3        98112\n";
        assert_eq!(parse_token_bytes(text), Some(98112));
        assert_eq!(parse_token_bytes("Warning: not supported"), None);
    }

    #[test]
    fn ltis_from_print_at() {
        let text = "(@1 ^name beta ^value 2 [+0.000])\n(@2 ^name alpha ^next @1 [+1.000])\n";
        let n = parse_nodes(text);
        assert_eq!(n.len(), 2);
        assert_eq!(n[1].id, "@2");
        assert_eq!(
            n[1].wmes,
            vec![
                ("name".into(), "alpha".into()),
                ("next".into(), "@1".into())
            ]
        );
        assert_eq!(n[1].activation, Some(1.0));
    }

    #[test]
    fn episodes_with_several_values_and_wrapped_lines() {
        let text = "========\n   Episode 3\n========\n\
            (<id0> ^io <id1> ^operator* <id2> <id3>\n      ^type state ^name |two words|)\n\
            (<id2> ^name pick ^value b)\n";
        let n = parse_nodes(text);
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].id, "<id0>");
        assert_eq!(n[0].wmes[1], ("operator*".into(), "<id2>".into()));
        assert_eq!(n[0].wmes[2], ("operator*".into(), "<id3>".into()));
        assert_eq!(n[0].wmes[4], ("name".into(), "|two words|".into()));
    }

    #[test]
    fn short_term_ids_with_ltis() {
        let n = parse_nodes("(R3 ^retrieved L3 (@2) ^success Q1)");
        assert_eq!(n[0].wmes[0], ("retrieved".into(), "L3 (@2)".into()));
        assert_eq!(n[0].wmes[1], ("success".into(), "Q1".into()));
    }

    #[test]
    fn summary_tables() {
        let text = "=====\n   Semantic Memory Summary\n=====\nEnabled                 on   \n\
            Storage           Memory   (append after init)\nNodes      2\nRetrieves:     0\n";
        let rows = parse_table(text);
        assert_eq!(table_value(&rows, "enabled"), Some("on"));
        assert_eq!(table_value(&rows, "Storage"), Some("Memory"));
        assert_eq!(table_value(&rows, "Nodes"), Some("2"));
        assert_eq!(table_value(&rows, "Retrieves"), Some("0"));
    }

    #[test]
    fn rl_values() {
        let v = parse_rl("rl*right*value  8.000000 7.940117\nrl*left*value  0.000000 0\n");
        let evidence = "rl*a  20.000000 0.570545  count 20 variance 0.159781 simulated 0\nrl*b 0.1 0.2 3 0.5\nno such rule\n";
        let e = parse_rl(evidence);
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].updates, e[0].value), (20, 0.570545));
        assert_eq!((e[1].updates, e[1].value), (3, 0.5));
        assert_eq!(v[0].rule, "rl*right*value");
        assert_eq!(v[0].updates, 8);
        assert!((v[0].value - 7.940117).abs() < 1e-9);
        assert_eq!(v[1].value, 0.0);
    }

    #[test]
    fn explained_chunks() {
        let text = "Chunks available for explanation:\n   chunk*tie*prefer-a*t1-1 (c 1)\n";
        assert_eq!(parse_explained(text), vec!["chunk*tie*prefer-a*t1-1"]);
    }

    #[test]
    fn stats_numbers() {
        let text = "Soar 9.6.50 on vm\n\n11 productions (0 default, 11 user, 0 chunks)\n   + 0 justifications\n\
            Kernel:      0.008    0.012    0.001    0.014    0.350  |      0.385\n\
            Kernel CPU Time:       0.385 sec. \n Total  CPU Time:       0.400 sec.\n\
            23 decisions (16.747 msec/decision)\n4500 elaboration cycles (195.652 ec's per dc, 0.086 msec/ec)\n\
            8900 inner elaboration cycles\n2251 production firings (0.500 pf's per ec, 0.171 msec/pf)\n\
            14397 wme changes (7372 additions, 7025 removals)\nWM size: 347 current, 184.416 mean, 347 maximum\n";
        let s = parse_stats(text);
        assert_eq!(s.productions, 11);
        assert_eq!(s.user_rules, 11);
        assert_eq!(s.decisions, 23);
        assert_eq!(s.elaborations, 4500);
        assert_eq!(s.firings, 2251);
        assert_eq!(
            (s.wme_changes, s.wme_additions, s.wme_removals),
            (14397, 7372, 7025)
        );
        assert_eq!((s.wm_current, s.wm_max), (347, 347));
        assert!((s.wm_mean - 184.416).abs() < 1e-9);
        assert!((s.kernel_time - 0.385).abs() < 1e-9);
        assert!((s.total_time - 0.4).abs() < 1e-9);
        assert!((s.phases.output - 0.35).abs() < 1e-9);
    }

    #[test]
    fn outcomes() {
        assert_eq!(
            run_outcome("An agent halted during the run.", false),
            "halted"
        );
        assert_eq!(
            run_outcome("Run stopped (interrupted).", false),
            "interrupted"
        );
        assert_eq!(
            run_outcome("--> 2 decision cycles executed.", false),
            "stopped"
        );
        assert_eq!(run_outcome("bad", true), "error");
    }
}
