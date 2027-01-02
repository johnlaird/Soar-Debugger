//! Rules (stage 3): the rule browser, match counts per condition with the
//! failing condition, instantiations with their bindings, why-not for a
//! WME, and finding and replacing a rule in its source file.
//!
//! Like the state views, everything is read through ordinary commands
//! (`print --filename --name`, `matches --wmes`, `firing-counts`, `print`),
//! so it works with any kernel adapter. The parsers take the text that
//! Soar 9.6 prints. Soar-Rust before 0.1.0 has no `print --filename`; for
//! it a rule's file is found by reading the files the debugger
//! sourced ([`rules_in_sources`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::state::{Wme, parse_wme_line};

/// Rule kinds and the `print` flag that lists each.
pub const RULE_KINDS: [(&str, &str); 5] = [
    ("user", "--user"),
    ("default", "--default"),
    ("chunk", "--chunks"),
    ("justification", "--justifications"),
    ("template", "--template"),
];

/// One rule as the rule browser shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInfo {
    pub name: String,
    /// `user`, `default`, `chunk`, `justification` or `template`.
    pub kind: String,
    /// `propose`, `apply`, `elaborate`, `chunk`, `justification`,
    /// `template` or `other`, from the rule's name.
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// First line of the rule in its file, counted from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub firings: u64,
}

/// Reads `path: name` lines from `print --filename --name`. A rule typed at
/// the prompt has the file `_unknown_`, read as none. An RL rule's line goes
/// on with its update count, value and evidence, which are dropped.
pub fn parse_rule_list(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (file, name) = match line.rsplit_once(": ") {
            Some((file, name)) => (Some(file.trim()), name.trim()),
            None => (None, line),
        };
        let rl = crate::memories::rl_line(name);
        let name = rl.as_ref().map_or(name, |v| &v.rule);
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let file = file.filter(|f| !f.is_empty() && *f != "_unknown_");
        out.push((name.to_owned(), file.map(str::to_owned)));
    }
    out
}

/// Reads rule names from `print --name` (no file names): the first word of
/// each line, since an RL rule's line goes on with its update count and value.
pub fn parse_rule_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

/// Whether a kernel's error says its `print` has no `--filename` option
/// (Soar-Rust before 0.1.0: "print option 'filename' is not yet
/// implemented").
pub fn lacks_filename_option(error: &str) -> bool {
    error.contains("filename") && error.contains("not yet implemented")
}

/// The rules in the given Soar files and in the files they source, each
/// with the file it is in. Follows `source`, `pushd`, `popd` and `cd` as
/// Soar does, with each file read from its own folder. Where a rule is in
/// two files, the one sourced later wins, as it does in the kernel.
pub fn rules_in_sources(files: &[PathBuf]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    for f in files {
        visit_source(f, &mut out, &mut seen, 0);
    }
    out
}

/// The path a `source`, `pushd` or `cd` command names, from the text after
/// the command word: braced or quoted if it has spaces, after any options.
pub fn path_argument(rest: &str) -> Option<&str> {
    let rest = rest.trim();
    let arg = match rest.find(['{', '"']) {
        Some(i) => &rest[i..],
        None => rest.split_whitespace().rfind(|w| !w.starts_with('-'))?,
    };
    let arg = arg.trim().trim_matches(['"', '{', '}']);
    (!arg.is_empty()).then_some(arg)
}

fn visit_source(
    file: &Path,
    out: &mut HashMap<String, String>,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
) {
    let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
    if depth > 32 || !seen.insert(file.clone()) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    let shown = file.to_string_lossy().into_owned();
    for (name, _) in scan_rules(&text) {
        out.insert(name, shown.clone());
    }
    let mut dirs = vec![file.parent().map(Path::to_owned).unwrap_or_default()];
    for line in text.lines() {
        for command in line.split(';') {
            let command = command.trim();
            let first = command.split_whitespace().next().unwrap_or("");
            let arg = path_argument(&command[first.len()..]);
            let here = dirs.last().cloned().unwrap_or_default();
            match (first, arg) {
                ("source", Some(a)) => visit_source(&here.join(a), out, seen, depth + 1),
                ("pushd", Some(a)) => dirs.push(here.join(a)),
                ("popd", _) if dirs.len() > 1 => {
                    dirs.pop();
                }
                ("cd", Some(a)) => {
                    if let Some(top) = dirs.last_mut() {
                        *top = here.join(a);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The role a rule plays, from Soar's naming conventions
/// (`task*propose*op`, `task*apply*op`, `task*elaborate*...`).
pub fn role_of(name: &str, kind: &str) -> &'static str {
    match kind {
        "chunk" => return "chunk",
        "justification" => return "justification",
        "template" => return "template",
        _ => {}
    }
    for part in name.split('*') {
        match part {
            "propose" => return "propose",
            "apply" => return "apply",
            "elaborate" | "elaboration" => return "elaborate",
            _ => {}
        }
    }
    "other"
}

/// Reads `firing-counts` output: `     2:  rule-name` lines.
pub fn parse_firing_counts(text: &str) -> HashMap<String, u64> {
    text.lines()
        .filter_map(|l| {
            let (n, name) = l.trim().split_once(':')?;
            Some((name.trim().to_owned(), n.trim().parse().ok()?))
        })
        .filter(|(name, _): &(String, u64)| !name.is_empty())
        .collect()
}

// ---- Source files ----

/// Where a rule's `sp {...}` stands in a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSpan {
    /// Lines, counted from 1; `end_line` holds the closing brace.
    pub start_line: u32,
    pub end_line: u32,
    /// Byte offsets of `sp` and one past the closing brace.
    #[serde(skip)]
    pub start: usize,
    #[serde(skip)]
    pub end: usize,
}

/// Finds every `sp {name ...}` (and `gp`) in a source file, skipping
/// comments and `|quoted|` text.
pub fn scan_rules(source: &str) -> Vec<(String, SourceSpan)> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1u32;
    let mut line_start = true;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            line += 1;
            line_start = true;
            i += 1;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' || c == b';' {
            if c == b';' {
                line_start = true;
            }
            i += 1;
            continue;
        }
        if c == b'#' && line_start {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let at_command = line_start;
        line_start = false;
        if at_command
            && (source[i..].starts_with("sp") || source[i..].starts_with("gp"))
            && let Some((name, open)) = rule_header(source, i + 2)
            && let Some((close, lines)) = matching_brace(source, open)
        {
            out.push((
                name,
                SourceSpan {
                    start_line: line,
                    end_line: line + lines,
                    start: i,
                    end: close + 1,
                },
            ));
            line += lines;
            i = close + 1;
            continue;
        }
        // Skip the rest of this command word.
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b';' {
            if bytes[i] == b'{' {
                // A braced argument (for example to `proc`): skip it whole.
                match matching_brace(source, i) {
                    Some((close, lines)) => {
                        line += lines;
                        i = close;
                    }
                    None => return out,
                }
            }
            i += 1;
        }
    }
    out
}

/// After `sp`: optional spaces, `{`, optional space, the name. Returns the
/// name and the offset of the brace.
fn rule_header(source: &str, from: usize) -> Option<(String, usize)> {
    let rest = &source[from..];
    let trimmed = rest.trim_start_matches([' ', '\t']);
    let open = from + (rest.len() - trimmed.len());
    let body = trimmed.strip_prefix('{')?;
    let body = body.trim_start();
    let name: String = body
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '}' && *c != '(')
        .collect();
    // Soar prints a name that could be read as something else in bars
    // (`|p*a|`), but its commands take it only without them.
    let name = name.trim_matches('"');
    let name = name
        .strip_prefix('|')
        .and_then(|n| n.strip_suffix('|'))
        .unwrap_or(name);
    (!name.is_empty()).then_some((name.to_owned(), open))
}

/// The offset of the brace that closes the one at `open`, and how many
/// newlines lie between them.
fn matching_brace(source: &str, open: usize) -> Option<(usize, u32)> {
    let bytes = source.as_bytes();
    let mut depth = 0i32;
    let mut lines = 0;
    let mut i = open;
    let mut in_bar = false;
    let mut line_start = false;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            lines += 1;
            line_start = true;
            i += 1;
            continue;
        }
        if in_bar {
            if c == b'\\' {
                i += 1;
            } else if c == b'|' {
                in_bar = false;
            }
        } else {
            match c {
                b'|' => in_bar = true,
                b'#' if line_start => {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((i, lines));
                    }
                }
                _ => {}
            }
        }
        if !c.is_ascii_whitespace() {
            line_start = false;
        }
        i += 1;
    }
    None
}

/// The source with the rule `name` replaced by `text`. `None` if the file
/// has no such rule.
pub fn replace_rule(source: &str, name: &str, text: &str) -> Option<String> {
    let (_, span) = scan_rules(source).into_iter().find(|(n, _)| n == name)?;
    let mut out = String::with_capacity(source.len() + text.len());
    out.push_str(&source[..span.start]);
    out.push_str(text.trim_end());
    out.push_str(&source[span.end..]);
    Some(out)
}

/// The name in `sp {name ...}`.
pub fn rule_name_of(text: &str) -> Option<String> {
    let t = text.trim_start();
    let rest = t.strip_prefix("sp").or_else(|| t.strip_prefix("gp"))?;
    rule_header(rest, 0).map(|(name, _)| name)
}

// ---- Matches ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConditionKind {
    Condition,
    /// `-{`: the start of a conjunctive negation.
    NccStart,
    /// `}`: its end, with the count of tokens that pass it.
    NccEnd,
}

/// One line of `matches` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchCondition {
    pub kind: ConditionKind,
    pub text: String,
    /// Partial matches that reach this condition; `None` below a condition
    /// with none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The first condition with no match (`>>>>`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failing: bool,
    /// Nesting inside conjunctive negations; 0 at the top.
    pub depth: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub negated: bool,
    /// For the failing condition: the partial matches that reach it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Vec<Wme>>,
    /// For the failing condition: the WMEs that pass its own tests, the
    /// closest to matching.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub right: Vec<Wme>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instantiation {
    pub wmes: Vec<Wme>,
    /// Variable bindings, from the conditions and the WMEs that match them.
    pub bindings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Matches {
    pub conditions: Vec<MatchCondition>,
    pub complete: u64,
    /// Top-level conditions that have matches, and how many there are.
    pub matched: usize,
    pub total: usize,
    pub instantiations: Vec<Instantiation>,
}

impl Matches {
    /// The first top-level condition with no match.
    pub fn failing(&self) -> Option<&MatchCondition> {
        self.conditions.iter().find(|c| c.failing && c.depth == 0)
    }
}

#[derive(PartialEq)]
enum Mode {
    Conditions,
    Left,
    Right,
    Complete,
}

/// Reads `matches --wmes <rule>`.
pub fn parse_matches(text: &str) -> Matches {
    let mut conditions: Vec<MatchCondition> = Vec::new();
    let mut complete = 0;
    let mut tokens: Vec<Vec<Wme>> = Vec::new();
    let mut token: Vec<Wme> = Vec::new();
    let mut complete_tokens: Vec<Vec<Wme>> = Vec::new();
    let mut mode = Mode::Conditions;
    let mut depth = 0u32;
    for raw in text.lines() {
        let t = raw.trim();
        if let Some(n) = t.strip_suffix(" complete matches.") {
            complete = n.trim().parse().unwrap_or(0);
            mode = Mode::Conditions;
            continue;
        }
        if t.starts_with("*** Matches For Left") {
            mode = Mode::Left;
            tokens.clear();
            token.clear();
            continue;
        }
        if t.starts_with("*** Matches for Right") {
            if !token.is_empty() {
                tokens.push(std::mem::take(&mut token));
            }
            if let Some(c) = conditions.last_mut() {
                c.left = std::mem::take(&mut tokens);
            }
            mode = Mode::Right;
            continue;
        }
        if t.starts_with("*** Complete Matches") {
            mode = Mode::Complete;
            token.clear();
            continue;
        }
        match mode {
            Mode::Left | Mode::Complete => {
                if let Some(w) = parse_wme_line(t) {
                    token.push(w);
                } else if t.is_empty() && !token.is_empty() {
                    let done = std::mem::take(&mut token);
                    if mode == Mode::Left {
                        tokens.push(done);
                    } else {
                        complete_tokens.push(done);
                    }
                }
                continue;
            }
            Mode::Right => {
                if t.is_empty() {
                    mode = Mode::Conditions;
                } else if let Some(c) = conditions.last_mut() {
                    // Several WMEs can share a line: `(1: ...) (2: ...)`.
                    for part in t.split_inclusive(')') {
                        if let Some(w) = parse_wme_line(part.trim()) {
                            c.right.push(w);
                        }
                    }
                }
                continue;
            }
            Mode::Conditions => {}
        }
        if t.is_empty() {
            continue;
        }
        if t == "-{" {
            conditions.push(MatchCondition {
                kind: ConditionKind::NccStart,
                text: "-{".to_owned(),
                count: None,
                failing: false,
                depth,
                negated: true,
                left: Vec::new(),
                right: Vec::new(),
            });
            depth += 1;
            continue;
        }
        if let Some(count) = t.strip_suffix('}')
            && is_count_field(count.trim())
        {
            depth = depth.saturating_sub(1);
            let (count, failing) = read_count(count.trim());
            conditions.push(MatchCondition {
                kind: ConditionKind::NccEnd,
                text: "}".to_owned(),
                count,
                failing,
                depth,
                negated: true,
                left: Vec::new(),
                right: Vec::new(),
            });
            continue;
        }
        let Some(open) = t.find('(') else { continue };
        let field = t[..open].trim();
        if !is_count_field(field) {
            continue;
        }
        let (count, failing) = read_count(field);
        let cond = t[open..].to_owned();
        let negated = cond.contains(" -^") || cond.starts_with("-(");
        conditions.push(MatchCondition {
            kind: ConditionKind::Condition,
            text: cond,
            count,
            failing,
            depth,
            negated,
            left: Vec::new(),
            right: Vec::new(),
        });
    }
    if !token.is_empty() && mode == Mode::Complete {
        complete_tokens.push(token);
    }
    // Top-level entries: conditions at depth 0 and whole negations (their
    // end lines carry the count).
    let top: Vec<&MatchCondition> = conditions
        .iter()
        .filter(|c| c.depth == 0 && c.kind != ConditionKind::NccStart)
        .collect();
    let total = top.len();
    let matched = top
        .iter()
        .filter(|c| c.count.is_some_and(|n| n > 0))
        .count();
    let positive: Vec<&str> = conditions
        .iter()
        .filter(|c| c.depth == 0 && c.kind == ConditionKind::Condition && !c.negated)
        .map(|c| c.text.as_str())
        .collect();
    let instantiations = complete_tokens
        .into_iter()
        .map(|wmes| Instantiation {
            bindings: bindings(&positive, &wmes),
            wmes,
        })
        .collect();
    Matches {
        conditions,
        complete,
        matched,
        total,
        instantiations,
    }
}

fn is_count_field(s: &str) -> bool {
    s.is_empty() || s == ">>>>" || s.chars().all(|c| c.is_ascii_digit())
}

fn read_count(s: &str) -> (Option<u64>, bool) {
    match s {
        ">>>>" => (Some(0), true),
        "" => (None, false),
        n => (n.parse().ok(), false),
    }
}

/// Splits on whitespace, keeping `|quoted text|` and `(nested calls)`
/// whole.
fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut bar = false;
    let mut parens = 0;
    for c in s.chars() {
        if bar {
            cur.push(c);
            if c == '|' {
                bar = false;
            }
            continue;
        }
        match c {
            '|' => {
                bar = true;
                cur.push(c);
            }
            '(' => {
                parens += 1;
                cur.push(c);
            }
            ')' => {
                parens -= 1;
                cur.push(c);
            }
            c if c.is_whitespace() && parens == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// One test field of a condition: a single token, or the tokens of a
/// `{ ... }` conjunction or `<< ... >>` disjunction.
fn next_field(toks: &[String], i: &mut usize) -> Vec<String> {
    let Some(first) = toks.get(*i) else {
        return Vec::new();
    };
    *i += 1;
    let (open, close) = if first.starts_with('{') {
        ('{', '}')
    } else if first == "<<" {
        ('<', '>')
    } else {
        return vec![first.clone()];
    };
    let mut out = vec![first.clone()];
    if open == '{' && first.ends_with('}') && first.len() > 1 {
        return out;
    }
    while let Some(t) = toks.get(*i) {
        *i += 1;
        out.push(t.clone());
        if (close == '}' && t.ends_with('}')) || (close == '>' && t == ">>") {
            break;
        }
    }
    out
}

fn is_variable(s: &str) -> bool {
    s.len() > 2 && s.starts_with('<') && s.ends_with('>') && !s.starts_with("<<")
}

const RELATIONS: [&str; 6] = ["<>", "<", ">", "<=", ">=", "<=>"];

/// Variables a field binds: a lone variable, or one in a conjunction that
/// no relation precedes.
fn bound_variables(field: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut prev: Option<&str> = None;
    for t in field {
        let t = t.trim_start_matches('{').trim_end_matches('}');
        if is_variable(t) && !prev.is_some_and(|p| RELATIONS.contains(&p)) {
            out.push(t.to_owned());
        }
        if !t.is_empty() {
            prev = Some(t);
        }
    }
    out
}

/// Bindings of one complete match: each positive condition (one attribute
/// test each, as `matches` prints them) beside the WME that matched it.
fn bindings(conditions: &[&str], wmes: &[Wme]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if conditions.len() != wmes.len() {
        return out;
    }
    for (cond, wme) in conditions.iter().zip(wmes) {
        let inner = cond.trim().trim_start_matches('(').trim_end_matches(')');
        let toks = tokens(inner);
        let mut i = 0;
        if matches!(toks.first().map(String::as_str), Some("state" | "impasse")) {
            i = 1;
        }
        let id = next_field(&toks, &mut i);
        // The attribute: `^name`, or `^` then a field, or `^{ ... }`.
        let attr = match toks.get(i).map(String::as_str) {
            Some("^") => {
                i += 1;
                next_field(&toks, &mut i)
            }
            Some(t) if t.starts_with('^') => {
                let rest = t[1..].to_owned();
                let mut copy = toks.clone();
                copy[i] = rest;
                next_field(&copy, &mut i)
            }
            _ => Vec::new(),
        };
        let value = next_field(&toks, &mut i);
        for (field, val) in [(id, &wme.id), (attr, &wme.attr), (value, &wme.value)] {
            for var in bound_variables(&field) {
                out.entry(var).or_insert_with(|| val.clone());
            }
        }
    }
    out
}

// ---- Why-not ----

/// One RHS action that makes a WME: `(<id> ^attr value)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub id: String,
    pub attr: String,
    pub value: String,
    /// A reject (`-`): the action removes the WME.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removes: bool,
}

/// Splits `print --all` output into each rule's name and text.
pub fn split_rules(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if (line.starts_with("sp {") || line.starts_with("gp {"))
            && let Some(name) = rule_name_of(line)
        {
            out.push((name, String::new()));
        }
        if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// The actions of a rule that add WMEs or preferences, from its text.
pub fn parse_actions(rule: &str) -> Vec<Action> {
    let Some((_, rhs)) = rule.split_once("-->") else {
        return Vec::new();
    };
    let rhs = rhs.trim_end().trim_end_matches('}');
    let mut out = Vec::new();
    for action in tokens(rhs) {
        let Some(inner) = action.strip_prefix('(').and_then(|a| a.strip_suffix(')')) else {
            continue;
        };
        let toks = tokens(inner);
        let Some(id) = toks.first() else { continue };
        if !is_variable(id) && !crate::state::is_identifier(id) {
            continue; // a function call such as (write ...) or (halt)
        }
        let mut attr: Option<String> = None;
        let mut i = 1;
        while i < toks.len() {
            let t = &toks[i];
            i += 1;
            if let Some(a) = t.strip_prefix('^') {
                attr = Some(a.to_owned());
                continue;
            }
            let Some(attr) = &attr else { continue };
            if is_preference(t) {
                if t == "-"
                    && let Some(last) = out.last_mut()
                {
                    let last: &mut Action = last;
                    if &last.attr == attr && last.id == *id {
                        last.removes = true;
                    }
                }
                // A binary preference's referent is not a value.
                if matches!(t.as_str(), "=" | ">" | "<")
                    && toks
                        .get(i)
                        .is_some_and(|n| !n.starts_with('^') && !is_preference(n))
                {
                    i += 1;
                }
                continue;
            }
            out.push(Action {
                id: id.clone(),
                attr: attr.clone(),
                value: t.clone(),
                removes: false,
            });
        }
    }
    out
}

fn is_preference(t: &str) -> bool {
    matches!(t, "+" | "-" | "!" | "~" | "@" | "=" | ">" | "<" | "&")
}

/// A WME pattern such as `(J2 ^contents 1)`; `*` and variables match
/// anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub id: Option<String>,
    pub attr: Option<String>,
    pub value: Option<String>,
}

pub fn parse_pattern(text: &str) -> Option<Pattern> {
    let inner = text.trim().trim_start_matches('(').trim_end_matches(')');
    let toks = tokens(inner);
    let (id, attr, value) = match toks.as_slice() {
        [id, attr] => (id, attr, None),
        [id, attr, value, ..] => (id, attr, Some(value)),
        _ => return None,
    };
    let attr = attr.strip_prefix('^')?;
    let any = |s: &str| (s != "*" && !is_variable(s)).then(|| s.to_owned());
    Some(Pattern {
        id: any(id),
        attr: any(attr),
        value: value.and_then(|v| any(v)),
    })
}

/// How well an action fits a pattern: `Some(2)` when its attribute and
/// value are the pattern's own constants, less when they are variables
/// that could take them, `None` when it cannot make such a WME.
pub fn fits(action: &Action, pattern: &Pattern) -> Option<u8> {
    if action.removes {
        return None;
    }
    let field = |rule: &str, want: &Option<String>| -> Option<u8> {
        match want {
            None => Some(1),
            Some(w) if unquote(rule) == unquote(w) => Some(1),
            Some(_) if is_variable(rule) => Some(0),
            Some(_) => None,
        }
    };
    Some(field(&action.attr, &pattern.attr)? + field(&action.value, &pattern.value)?)
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .unwrap_or(s)
}

/// A rule that could make the WME a why-not query asks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhyNotCandidate {
    pub rule: String,
    pub action: String,
    /// Attribute and value are the pattern's constants (not variables).
    pub exact: bool,
    pub matched: usize,
    pub total: usize,
    pub complete: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failing: Option<String>,
}

/// Rules whose actions could make a WME like `pattern`, best fits first.
pub fn creators(rules: &[(String, String)], pattern: &Pattern) -> Vec<(String, Action, bool)> {
    let mut found: Vec<(u8, String, Action)> = Vec::new();
    for (name, text) in rules {
        let best = parse_actions(text)
            .into_iter()
            .filter_map(|a| fits(&a, pattern).map(|s| (s, a)))
            .max_by_key(|(s, _)| *s);
        if let Some((score, action)) = best
            && score > 0
        {
            found.push((score, name.clone(), action));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found
        .into_iter()
        .map(|(score, name, action)| (name, action, score == 2))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MATCHES_FAILING: &str = "   1 (state <s> ^name water-jug)\n>>>> (<s> ^operator <o>)\n*** Matches For Left ***\n(18: S1 ^name water-jug)\n \n*** Matches for Right ***\n(72: S2 ^operator O4)\n \n     (<o> ^name empty)\n     (<j> ^contents <contents>)\n\n0 complete matches.\n";

    const MATCHES_COMPLETE: &str = "   1 (state <s> ^name water-jug)\n   2 (<s> ^jug <j>)\n   2 (<j> ^empty { > 0 <e*1> })\n\n2 complete matches.\n*** Complete Matches ***\n(18: S1 ^name water-jug)\n (19: S1 ^jug J1)\n (30: J1 ^empty 5)\n \n(18: S1 ^name water-jug)\n (20: S1 ^jug I4)\n (29: I4 ^empty 3)\n \n";

    const MATCHES_NCC: &str = "   1 (state <s> ^name water-jug)\n   1 (<s> -^foo bar)\n    -{\n        2 (<s> ^jug <j>)\n     >>>> (<j> ^volume 99)\n     *** Matches For Left ***\n     (18: S1 ^name water-jug)\n (20: S1 ^jug I4)\n \n     *** Matches for Right ***\n     \n   1 }\n\n1 complete matches.\n*** Complete Matches ***\n(18: S1 ^name water-jug)\n \n";

    #[test]
    fn reads_the_failing_condition_and_closest_wmes() {
        let m = parse_matches(MATCHES_FAILING);
        assert_eq!(m.complete, 0);
        assert_eq!((m.matched, m.total), (1, 4));
        let f = m.failing().unwrap();
        assert_eq!(f.text, "(<s> ^operator <o>)");
        assert_eq!(f.left.len(), 1);
        assert_eq!(f.left[0][0].timetag, 18);
        assert_eq!(f.right.len(), 1);
        assert_eq!(f.right[0].value, "O4");
        assert_eq!(m.conditions[2].count, None);
    }

    #[test]
    fn reads_instantiations_with_bindings() {
        let m = parse_matches(MATCHES_COMPLETE);
        assert_eq!(m.complete, 2);
        assert!(m.failing().is_none());
        assert_eq!(m.instantiations.len(), 2);
        let b = &m.instantiations[1].bindings;
        assert_eq!(b["<s>"], "S1");
        assert_eq!(b["<j>"], "I4");
        assert_eq!(b["<e*1>"], "3");
    }

    #[test]
    fn negations_do_not_fail_the_rule() {
        let m = parse_matches(MATCHES_NCC);
        assert_eq!(m.complete, 1);
        assert!(m.failing().is_none());
        assert_eq!((m.matched, m.total), (3, 3));
        let inner = m.conditions.iter().find(|c| c.failing).unwrap();
        assert_eq!(inner.depth, 1);
        assert_eq!(inner.left.len(), 1);
        assert_eq!(inner.left[0].len(), 2);
        // The negated condition has no WME: the one positive binds <s>.
        assert_eq!(m.instantiations[0].bindings["<s>"], "S1");
    }

    #[test]
    fn binds_attribute_variables_but_not_relational_tests() {
        let b = bindings(
            &[
                "(state <s> ^{ << a b >> <a*1> } <x>)",
                "(<s> ^jug { <> <x> <j> })",
            ],
            &[
                Wme {
                    timetag: 1,
                    id: "S1".into(),
                    attr: "a".into(),
                    value: "J1".into(),
                    acceptable: false,
                },
                Wme {
                    timetag: 2,
                    id: "S1".into(),
                    attr: "jug".into(),
                    value: "J2".into(),
                    acceptable: false,
                },
            ],
        );
        assert_eq!(b["<a*1>"], "a");
        assert_eq!(b["<x>"], "J1");
        assert_eq!(b["<j>"], "J2");
    }

    #[test]
    fn finds_rules_in_sourced_files() {
        let dir = std::env::temp_dir().join(format!("rules-in-sources-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("elaborations")).unwrap();
        std::fs::write(
            dir.join("top.soar"),
            "pushd elaborations\nsource _firstload.soar\npopd\nsource \"ops.soar\"\nsp {top*rule (state <s>) --> (<s> ^a b)}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("elaborations").join("_firstload.soar"),
            "sp {elab*state (state <s>) --> (<s> ^c d)}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("ops.soar"),
            "sp {ops*propose*x (state <s>) --> (<s> ^operator <o> +)}\nsource top.soar\n",
        )
        .unwrap();
        let found = rules_in_sources(&[dir.join("top.soar")]);
        let file = |n: &str| Path::new(&found[n]).file_name().unwrap().to_owned();
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(file("top*rule"), "top.soar");
        assert_eq!(file("elab*state"), "_firstload.soar");
        assert_eq!(file("ops*propose*x"), "ops.soar");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            parse_rule_names("wj*propose*fill \nrl*left 0 0.5\n\n"),
            ["wj*propose*fill", "rl*left"]
        );
        assert!(lacks_filename_option(
            "Warning: print option 'filename' is not yet implemented in Soar-Rust."
        ));
    }

    #[test]
    fn lists_rules_with_files_and_roles() {
        let list = parse_rule_list(
            "/a/b.soar: wj*propose*fill \n_unknown_: typed*rule \nbare \n/a/b.soar: rl*left  2.000000 1.104894  count 2 variance 0.1 simulated 0\nnot a rule\n",
        );
        assert_eq!(
            list[0],
            ("wj*propose*fill".into(), Some("/a/b.soar".into()))
        );
        assert_eq!(list[1], ("typed*rule".into(), None));
        assert_eq!(list[2], ("bare".into(), None));
        assert_eq!(list[3], ("rl*left".into(), Some("/a/b.soar".into())));
        assert_eq!(list.len(), 4);
        assert_eq!(role_of("wj*apply*pour*empty", "user"), "apply");
        assert_eq!(role_of("chunk-1*d3", "chunk"), "chunk");
        assert_eq!(role_of("top-goal*halt", "default"), "other");
        let fc = parse_firing_counts("     2:  a*b\n    10:  c\n");
        assert_eq!(fc["c"], 10);
    }

    const SOURCE: &str = "# rules\n# sp {commented*out (state <s>) --> (<s> ^a b)}\nsource other.soar\n\nsp {first\n   (state <s> ^name |a } brace|)\n-->\n   (<s> ^x y)\n}\n\nsp {second (state <s>) --> (<s> ^z 1)}\n";

    #[test]
    fn finds_rules_in_source_files() {
        let rules = scan_rules(SOURCE);
        let names: Vec<&str> = rules.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["first", "second"]);
        assert_eq!(rules[0].1.start_line, 5);
        assert_eq!(rules[0].1.end_line, 9);
        assert_eq!(rules[1].1.start_line, 11);
        let replaced =
            replace_rule(SOURCE, "first", "sp {first (state <s>) --> (<s> ^x z)}").unwrap();
        assert!(replaced.contains("sp {first (state <s>) --> (<s> ^x z)}\n\nsp {second"));
        assert!(replaced.starts_with("# rules\n"));
        assert_eq!(
            rule_name_of("  sp {new*rule\n (state"),
            Some("new*rule".into())
        );
    }

    #[test]
    fn finds_actions_that_could_make_a_wme() {
        let rule = "sp {water-jug*apply*fill\n    (state <s> ^operator <o>)\n    -->\n    (<j> ^contents <volume> ^contents <contents> -)\n    (<ss> ^operator <o2> < <o1>)\n    (write (crlf) |done|)\n}\n";
        let actions = parse_actions(rule);
        assert_eq!(actions.len(), 3);
        assert!(!actions[0].removes);
        assert!(actions[1].removes);
        assert_eq!(actions[2].value, "<o2>");
        let p = parse_pattern("(J2 ^contents 1)").unwrap();
        assert_eq!(p.id.as_deref(), Some("J2"));
        assert_eq!(fits(&actions[0], &p), Some(1));
        let rules = vec![
            ("fill".to_owned(), rule.to_owned()),
            (
                "exact".to_owned(),
                "sp {exact (state <s>) --> (<s> ^contents 1)}".to_owned(),
            ),
            (
                "other".to_owned(),
                "sp {other (state <s>) --> (<s> ^volume 1)}".to_owned(),
            ),
        ];
        let c = creators(&rules, &p);
        let names: Vec<&str> = c.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(names, ["exact", "fill"]);
        assert!(c[0].2);
        let any = parse_pattern("(<x> ^volume *)").unwrap();
        assert_eq!(any.value, None);
    }

    #[test]
    fn splits_print_all_output() {
        let r = split_rules(
            "sp {|a*b|\n (state <s>)\n -->\n (<s> ^x 1)\n}\n\nsp {b\n (state <s>)\n -->\n (<s> ^y 2)\n}\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, "a*b");
        assert!(r[1].1.contains("^y 2"));
    }
}
