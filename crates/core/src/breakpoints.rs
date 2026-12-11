//! Conditional breakpoints, tested by the core as the trace arrives.
//!
//! With a Soar 9.6 kernel over SML, the core sees each decision, firing and
//! WME change as a trace event (see [`crate::history`]) and stops the
//! kernel when a breakpoint's condition holds. The kernel runs on while the
//! stop request travels, so a run may end a phase or two after the hit; the
//! hit itself is marked at its decision.

use serde::{Deserialize, Serialize};

use crate::history::Observed;
use crate::state::Wme;

/// What a breakpoint tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Condition {
    /// Decision N starts.
    #[serde(rename_all = "camelCase")]
    Decision { decision: u64 },
    /// An operator whose name matches (`*` matches anything) is selected at
    /// `min_depth` or deeper.
    #[serde(rename_all = "camelCase")]
    Operator {
        name: String,
        #[serde(default)]
        min_depth: u32,
    },
    /// A rule whose name matches fires.
    #[serde(rename_all = "camelCase")]
    Rule { name: String },
    /// A WME matching a pattern such as `(<s> ^failed-operator <f>)`
    /// appears (or, with `disappears`, is removed).
    #[serde(rename_all = "camelCase")]
    Wme {
        pattern: String,
        #[serde(default)]
        disappears: bool,
    },
    /// An impasse (empty for any, or for example `state no-change`) at
    /// `min_depth` or deeper.
    #[serde(rename_all = "camelCase")]
    Impasse {
        #[serde(default)]
        impasse: String,
        #[serde(default)]
        min_depth: u32,
    },
    /// A command is put on the output link.
    Output,
    /// Something under the input link changes.
    Input,
    /// The same operator is selected `count` times in a row at one depth
    /// (an optional name narrows it).
    #[serde(rename_all = "camelCase")]
    Repeat {
        count: u32,
        #[serde(default)]
        name: String,
    },
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Breakpoint {
    #[serde(default)]
    pub id: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(flatten)]
    pub condition: Condition,
    /// Times hit since it was set.
    #[serde(default)]
    pub hits: u64,
}

/// A breakpoint hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub id: u32,
    pub decision: u64,
    pub description: String,
}

/// The breakpoints, and what the repeat test remembers.
#[derive(Debug, Default)]
pub struct Breakpoints {
    list: Vec<Breakpoint>,
    next_id: u32,
    /// Per depth (index 0 is depth 1): the last operator name and how many
    /// times in a row it was selected there, and the decision it started.
    repeats: Vec<(String, u32, u64)>,
}

impl Breakpoints {
    pub fn list(&self) -> &[Breakpoint] {
        &self.list
    }

    pub fn any_enabled(&self) -> bool {
        self.list.iter().any(|b| b.enabled)
    }

    /// Replaces the breakpoints. Those that keep their id keep their hit
    /// count; new ones get ids. Returns an error for a bad WME pattern.
    pub fn set(&mut self, new: Vec<Breakpoint>) -> Result<(), String> {
        for b in &new {
            if let Condition::Wme { pattern, .. } = &b.condition {
                Pattern::parse(pattern)?;
            }
        }
        let mut out = Vec::new();
        for mut b in new {
            match self.list.iter().find(|o| o.id == b.id && b.id != 0) {
                Some(old) => b.hits = old.hits,
                None => {
                    self.next_id += 1;
                    b.id = self.next_id;
                    b.hits = 0;
                }
            }
            out.push(b);
        }
        self.list = out;
        Ok(())
    }

    /// Tests what one trace item meant against every enabled breakpoint.
    pub fn check(&mut self, decision: u64, observed: &[Observed]) -> Vec<Hit> {
        let mut hits = Vec::new();
        for o in observed {
            // Track repeated operators whether or not a breakpoint asks.
            let repeat = self.track_repeat(o, decision);
            for b in &mut self.list {
                if !b.enabled {
                    continue;
                }
                if let Some(description) = test(&b.condition, o, repeat.as_ref()) {
                    b.hits += 1;
                    hits.push(Hit {
                        id: b.id,
                        decision,
                        description,
                    });
                }
            }
        }
        hits
    }

    /// Updates the per-depth repeat counts; returns (name, depth, count,
    /// since) when an operator is selected.
    fn track_repeat(&mut self, o: &Observed, decision: u64) -> Option<(String, u32, u32, u64)> {
        match o {
            Observed::Operator { depth, name, .. } => {
                let i = depth.saturating_sub(1) as usize;
                self.repeats.truncate(i + 1);
                while self.repeats.len() <= i {
                    self.repeats.push((String::new(), 0, decision));
                }
                let slot = &mut self.repeats[i];
                if slot.0 == *name {
                    slot.1 += 1;
                } else {
                    *slot = (name.clone(), 1, decision);
                }
                Some((name.clone(), *depth, slot.1, slot.2))
            }
            Observed::Impasse { depth, .. } => {
                // States deeper than this one are gone, so are their counts.
                self.repeats.truncate(*depth as usize);
                None
            }
            _ => None,
        }
    }

    /// Forgets the repeat counts (after `init-soar`).
    pub fn reset(&mut self) {
        self.repeats.clear();
    }
}

fn test(c: &Condition, o: &Observed, repeat: Option<&(String, u32, u32, u64)>) -> Option<String> {
    match (c, o) {
        (Condition::Decision { decision }, Observed::Decision(d)) if d == decision => {
            Some(format!("Decision {d}"))
        }
        (Condition::Operator { name, min_depth }, Observed::Operator { depth, id, name: n })
            if depth >= min_depth && glob(name, n) =>
        {
            Some(format!("Operator {n} ({id}) selected at depth {depth}"))
        }
        (Condition::Rule { name }, Observed::Firing(rule)) if glob(name, rule) => {
            Some(format!("Rule {rule} fired"))
        }
        (
            Condition::Wme {
                pattern,
                disappears: false,
            },
            Observed::Added(w),
        )
        | (
            Condition::Wme {
                pattern,
                disappears: true,
            },
            Observed::Removed(w),
        ) => {
            let p = Pattern::parse(pattern).ok()?;
            p.matches(w).then(|| {
                let verb = if matches!(o, Observed::Added(_)) {
                    "appeared"
                } else {
                    "was removed"
                };
                format!("{} {verb}", show_wme(w))
            })
        }
        (
            Condition::Impasse { impasse, min_depth },
            Observed::Impasse {
                depth,
                id,
                impasse: kind,
            },
        ) if depth >= min_depth && (impasse.is_empty() || kind.contains(impasse.as_str())) => {
            Some(format!("Impasse: {kind} ({id}) at depth {depth}"))
        }
        (Condition::Output, Observed::Output(w)) => {
            Some(format!("Output command {} {}", w.attr, w.value))
        }
        (Condition::Input, Observed::Input(w)) => Some(format!("Input changed: {}", show_wme(w))),
        (Condition::Repeat { count, name }, Observed::Operator { .. }) => {
            let (n, depth, times, since) = repeat?;
            (times == count && (name.is_empty() || glob(name, n))).then(|| {
                format!(
                    "{n} selected {times} times in a row at depth {depth}, since decision {since}"
                )
            })
        }
        _ => None,
    }
}

fn show_wme(w: &Wme) -> String {
    let plus = if w.acceptable { " +" } else { "" };
    format!("({} ^{} {}{plus})", w.id, w.attr, w.value)
}

/// Matches `*` against any run of characters.
pub fn glob(pattern: &str, text: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() || pattern == "*" {
        return true;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(part) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            match rest.find(part) {
                Some(p) => rest = &rest[p + part.len()..],
                None => return false,
            }
        }
    }
    true
}

/// A WME pattern: `(<s> ^attr value)`. Variables (`<x>`) and `*` match
/// anything; a variable used twice must match the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    fields: [String; 3],
}

impl Pattern {
    pub fn parse(text: &str) -> Result<Pattern, String> {
        let inner = text
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .trim();
        let words: Vec<&str> = inner.split_whitespace().filter(|w| *w != "+").collect();
        let bad =
            || format!("not a WME pattern: {text} (expected, for example, (<s> ^attr value))");
        if words.len() < 2 || words.len() > 3 {
            return Err(bad());
        }
        let attr = words[1].strip_prefix('^').ok_or_else(bad)?;
        Ok(Pattern {
            fields: [
                words[0].to_owned(),
                attr.to_owned(),
                words.get(2).map_or("*", |v| v).to_owned(),
            ],
        })
    }

    pub fn matches(&self, w: &Wme) -> bool {
        let values = [&w.id, &w.attr, &w.value];
        let mut bound: Vec<(&str, &str)> = Vec::new();
        for (p, v) in self.fields.iter().zip(values) {
            if p == "*" {
                continue;
            }
            if p.starts_with('<') && p.ends_with('>') {
                match bound.iter().find(|(name, _)| name == p) {
                    Some((_, b)) if b != v => return false,
                    Some(_) => {}
                    None => bound.push((p, v)),
                }
            } else if !p.eq_ignore_ascii_case(v) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, attr: &str, value: &str) -> Wme {
        Wme {
            timetag: 1,
            id: id.into(),
            attr: attr.into(),
            value: value.into(),
            acceptable: false,
        }
    }

    fn bp(c: Condition) -> Breakpoint {
        Breakpoint {
            id: 0,
            enabled: true,
            condition: c,
            hits: 0,
        }
    }

    #[test]
    fn globs_and_patterns() {
        assert!(glob(
            "thor-soar*apply*no-handle3",
            "thor-soar*apply*x*no-handle3"
        ));
        assert!(glob("go-to", "go-to"));
        assert!(!glob("go-to", "go-to2"));
        assert!(glob("go*", "go-to"));
        let p = Pattern::parse("(<s> ^failed-operator <f>)").unwrap();
        assert!(p.matches(&w("S1", "failed-operator", "O3")));
        assert!(!p.matches(&w("S1", "operator", "O3")));
        let same = Pattern::parse("(<a> ^self <a>)").unwrap();
        assert!(same.matches(&w("S1", "self", "S1")));
        assert!(!same.matches(&w("S1", "self", "S2")));
        assert!(
            Pattern::parse("(S1 ^io)")
                .unwrap()
                .matches(&w("S1", "io", "I1"))
        );
        assert!(Pattern::parse("S1 io I1").is_err());
    }

    #[test]
    fn tests_conditions() {
        let mut b = Breakpoints::default();
        b.set(vec![
            bp(Condition::Operator {
                name: "put".into(),
                min_depth: 3,
            }),
            bp(Condition::Repeat {
                count: 3,
                name: String::new(),
            }),
            bp(Condition::Wme {
                pattern: "(<s> ^failed-operator <f>)".into(),
                disappears: false,
            }),
            bp(Condition::Decision { decision: 7 }),
            bp(Condition::Impasse {
                impasse: "no-change".into(),
                min_depth: 2,
            }),
        ])
        .unwrap();
        assert_eq!(
            b.list().iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
        let op = |depth, name: &str| Observed::Operator {
            depth,
            id: "O9".into(),
            name: name.into(),
        };
        assert!(b.check(1, &[op(2, "put")]).is_empty());
        let hits = b.check(2, &[op(3, "put")]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].description, "Operator put (O9) selected at depth 3");
        // Twice at depth 2 so far, not counting the one at depth 3.
        assert!(b.check(3, &[op(1, "go")]).is_empty());
        assert!(b.check(4, &[op(1, "go")]).is_empty());
        let hits = b.check(5, &[op(1, "go")]);
        assert_eq!(hits[0].id, 2);
        assert!(
            hits[0]
                .description
                .contains("3 times in a row at depth 1, since decision 3")
        );
        let hits = b.check(6, &[Observed::Added(w("S1", "failed-operator", "O2"))]);
        assert_eq!(hits[0].description, "(S1 ^failed-operator O2) appeared");
        assert_eq!(b.check(7, &[Observed::Decision(7)])[0].id, 4);
        let imp = Observed::Impasse {
            depth: 2,
            id: "S4".into(),
            impasse: "state no-change".into(),
        };
        assert_eq!(b.check(8, &[imp])[0].id, 5);

        // Setting them again keeps ids and counts of those kept.
        let mut kept = b.list()[3].clone();
        kept.enabled = false;
        b.set(vec![kept]).unwrap();
        assert_eq!(b.list()[0].hits, 1);
        assert!(!b.any_enabled());
        assert!(
            b.set(vec![bp(Condition::Wme {
                pattern: "bad".into(),
                disappears: false
            })])
            .is_err()
        );
    }
}
