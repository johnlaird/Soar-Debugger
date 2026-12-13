//! Visual Soar datamaps: what working memory should look like.
//!
//! A Visual Soar project (`.vsa.json`, or the older `.vsa` with its `.dm`
//! file) holds a datamap: a graph whose vertices are identifiers, enumerations,
//! integers, floats and strings, and whose edges are attributes. The top
//! state is its root, and each high-level operator has its own substate
//! vertex. The project's layout says which files hold the rules written for
//! each substate.
//!
//! - [`Datamap::load`] reads a project.
//! - [`Checker`] follows an agent's trace and flags each WME whose attribute
//!   is not in the datamap where it appears, or whose value does not fit,
//!   naming the rule that made it (or the environment, for input). It also
//!   records which datamap attributes and enumerated values were created.
//! - [`Datamap::tested`] reads the project's rules for the attributes and
//!   values their conditions test, so that [`coverage`] can list what was
//!   never created, created but never tested, and tested but never created.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::rules::{self, Action, Pattern};
use crate::state::{GoalState, Wme};
use crate::trace::{TraceItem, TraceKind, is_identifier};

/// What a datamap vertex holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Id,
    Enum(Vec<String>),
    Int(i64, i64),
    Float(f64, f64),
    String,
    /// A foreign vertex whose type is unknown: anything fits.
    Any,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub attr: String,
    pub to: usize,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vertex {
    pub kind: Kind,
    pub edges: Vec<Edge>,
}

/// A substate's datamap: a high-level operator, or an impasse such as
/// `Impasse__Operator_Tie`.
#[derive(Debug, Clone, PartialEq)]
pub struct SubstateRoot {
    pub name: String,
    pub vertex: usize,
    /// The vertex of the state the operator is proposed in.
    pub parent: usize,
}

/// A project file, with the state vertex its rules are written for (`None`
/// for files in the top-level `all` folder, written for any state).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectFile {
    pub path: PathBuf,
    pub state: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Datamap {
    pub project: PathBuf,
    pub vertices: Vec<Vertex>,
    pub root: usize,
    pub substates: Vec<SubstateRoot>,
    pub files: Vec<ProjectFile>,
    /// What each rule in the project (and other files sourced) makes, to
    /// tell which of a wave's rules made a WME.
    pub actions: HashMap<String, Vec<Action>>,
}

/// Attributes whose subtrees the architecture makes and reads (memory
/// links, the state's own links): left out of coverage.
const ARCHITECTURE_ATTRS: &[&str] = &[
    "superstate",
    "top-state",
    "epmem",
    "smem",
    "reward-link",
    "quiescence",
];

impl Datamap {
    /// Reads a Visual Soar project: `.vsa.json`, or `.vsa` with its `.dm`.
    pub fn load(project: &Path) -> Result<Datamap, String> {
        let text = std::fs::read_to_string(project)
            .map_err(|e| format!("could not read {}: {e}", project.display()))?;
        let dir = project.parent().unwrap_or(Path::new("."));
        let mut dm = if project.to_string_lossy().ends_with(".json") {
            parse_json(&text, dir)?
        } else {
            parse_vsa(&text, dir)?
        };
        dm.project = project.to_path_buf();
        let files: Vec<PathBuf> = dm.files.iter().map(|f| f.path.clone()).collect();
        dm.read_actions(&files);
        Ok(dm)
    }

    /// Reads the actions of the rules in `files` (unreadable ones are skipped).
    pub fn read_actions(&mut self, files: &[PathBuf]) {
        for f in files {
            let Ok(text) = std::fs::read_to_string(f) else {
                continue;
            };
            for (name, span) in rules::scan_rules(&text) {
                let body = text.get(span.start..span.end).unwrap_or("");
                self.actions
                    .entry(name)
                    .or_insert_with(|| rules::parse_actions(body));
            }
        }
    }

    /// Of the rules that fired with it, those that could make `attr value`.
    fn makers(&self, fired: &[String], attr: &str, value: &str) -> Vec<String> {
        let pattern = Pattern {
            id: None,
            attr: Some(attr.to_owned()),
            value: Some(value.to_owned()),
        };
        let any_value = Pattern {
            value: None,
            ..pattern.clone()
        };
        let mut best: Vec<(u8, &String)> = Vec::new();
        for r in fired {
            let score = match self.actions.get(r) {
                // Rules it cannot read (chunks, rules typed at the prompt)
                // might have.
                None => Some(0),
                // The value fits best; else the attribute, as when the value
                // is computed, such as `(+ <c> 1)`.
                Some(acts) => acts
                    .iter()
                    .filter_map(|a| rules::fits(a, &pattern).map(|s| s + 2))
                    .max()
                    .or_else(|| {
                        acts.iter()
                            .any(|a| rules::fits(a, &any_value).is_some())
                            .then_some(1)
                    }),
            };
            if let Some(s) = score {
                best.push((s, r));
            }
        }
        let top = best.iter().map(|(s, _)| *s).max().unwrap_or(0);
        let mut out: Vec<String> = best
            .into_iter()
            .filter(|(s, _)| *s == top)
            .map(|(_, r)| r.clone())
            .collect();
        out.dedup();
        out
    }

    /// Every state vertex: the top state's and the substates'.
    pub fn state_vertices(&self) -> Vec<usize> {
        let mut v = vec![self.root];
        v.extend(self.substates.iter().map(|s| s.vertex));
        v
    }

    /// The substate datamap for a new state: the high-level operator named
    /// `operator` for an operator no-change, else the impasse's own node.
    /// Prefers one proposed in a state the superstate is known to be.
    pub fn substate_for(
        &self,
        impasse: &str,
        operator: Option<&str>,
        superstate: &BTreeSet<usize>,
    ) -> Option<usize> {
        let name = match impasse {
            "operator no-change" => operator?.to_owned(),
            "operator tie" => "Impasse__Operator_Tie".to_owned(),
            "operator conflict" => "Impasse__Operator_Conflict".to_owned(),
            "operator constraint-failure" => "Impasse__Operator_Constraint-Failure".to_owned(),
            "state no-change" => "Impasse__State_No-Change".to_owned(),
            _ => return None,
        };
        let named: Vec<&SubstateRoot> = self.substates.iter().filter(|s| s.name == name).collect();
        named
            .iter()
            .find(|s| superstate.contains(&s.parent))
            .or(named.first())
            .map(|s| s.vertex)
    }

    /// Whether `value` fits vertex `v`.
    pub fn fits(&self, v: usize, value: &str) -> bool {
        let id = is_identifier(value);
        match &self.vertices[v].kind {
            Kind::Id => id,
            Kind::Any => true,
            _ if id => false,
            Kind::Enum(choices) => choices.iter().any(|c| c == value),
            Kind::Int(lo, hi) => value.parse::<i64>().is_ok_and(|n| n >= *lo && n <= *hi),
            Kind::Float(lo, hi) => value.parse::<f64>().is_ok_and(|n| n >= *lo && n <= *hi),
            Kind::String => true,
        }
    }

    /// What vertex `v` holds, in words.
    pub fn describe(&self, v: usize) -> String {
        match &self.vertices[v].kind {
            Kind::Id => "an identifier".into(),
            Kind::Any => "anything".into(),
            Kind::Enum(c) => format!("one of {}", c.join(", ")),
            Kind::Int(lo, hi) => range(
                "an integer",
                *lo as f64,
                *hi as f64,
                i64::MIN as f64,
                i64::MAX as f64,
            ),
            Kind::Float(lo, hi) => range("a float", *lo, *hi, f64::NEG_INFINITY, f64::INFINITY),
            Kind::String => "a string".into(),
        }
    }

    /// An attribute as a path shows it: an identifier whose `^name` has a
    /// single value is named by it, as operators are: `operator(move)`.
    pub fn edge_label(&self, e: &Edge) -> String {
        if self.vertices[e.to].kind != Kind::Id || e.attr == "superstate" {
            return e.attr.clone();
        }
        let named =
            self.vertices[e.to]
                .edges
                .iter()
                .find_map(|n| match &self.vertices[n.to].kind {
                    Kind::Enum(c) if n.attr == "name" && c.len() == 1 => Some(c[0].clone()),
                    _ => None,
                });
        match named {
            Some(name) => format!("{}({name})", e.attr),
            None => e.attr.clone(),
        }
    }

    /// The edges and enumerated values the project's rules test, read from
    /// its files. Files that cannot be read are counted in `missing`.
    pub fn tested(&self) -> Tested {
        let mut t = Tested::default();
        let all_states = self.state_vertices();
        for f in &self.files {
            let Ok(text) = std::fs::read_to_string(&f.path) else {
                t.missing_files += 1;
                continue;
            };
            t.files += 1;
            let states = match f.state {
                Some(s) => vec![s],
                None => all_states.clone(),
            };
            for lhs in rule_conditions(&text) {
                t.rules += 1;
                self.test_conditions(&lhs, &states, &mut t);
            }
        }
        t
    }

    fn test_conditions(&self, conds: &[Condition], states: &[usize], t: &mut Tested) {
        let mut vars: HashMap<&str, BTreeSet<usize>> = HashMap::new();
        for c in conds {
            if c.is_state {
                vars.entry(&c.id)
                    .or_default()
                    .extend(states.iter().copied());
                // `state` tests `^type state`.
                for &v in states {
                    for (k, e) in self.vertices[v].edges.iter().enumerate() {
                        if e.attr == "type" && self.fits(e.to, "state") {
                            t.edges.insert((v, k));
                            t.values.insert((e.to, "state".to_owned()));
                        }
                    }
                }
            }
        }
        // Bind variables along the datamap until nothing new is found.
        for _ in 0..12 {
            let mut changed = false;
            for c in conds {
                let Some(from) = vars.get(c.id.as_str()).cloned() else {
                    continue;
                };
                for test in &c.tests {
                    let mut at = from.clone();
                    for (i, step) in test.path.iter().enumerate() {
                        if step.starts_with('<') {
                            at.clear();
                            break;
                        }
                        let last = i + 1 == test.path.len();
                        let mut next = BTreeSet::new();
                        for &v in &at {
                            for (k, e) in self.vertices[v].edges.iter().enumerate() {
                                if e.attr != *step {
                                    continue;
                                }
                                if last && !test.constants.is_empty() {
                                    // Only the edges a tested constant fits.
                                    let fit: Vec<&String> = test
                                        .constants
                                        .iter()
                                        .filter(|c| self.fits(e.to, c))
                                        .collect();
                                    if fit.is_empty() {
                                        continue;
                                    }
                                    for c in fit {
                                        t.values.insert((e.to, c.clone()));
                                    }
                                }
                                t.edges.insert((v, k));
                                next.insert(e.to);
                            }
                        }
                        at = next;
                    }
                    for var in &test.vars {
                        let ids: BTreeSet<usize> = at
                            .iter()
                            .copied()
                            .filter(|&v| self.vertices[v].kind == Kind::Id)
                            .collect();
                        if ids.is_empty() {
                            continue;
                        }
                        let entry = vars.entry(var.as_str()).or_default();
                        let before = entry.len();
                        entry.extend(ids);
                        changed |= entry.len() != before;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
}

fn range(what: &str, lo: f64, hi: f64, min: f64, max: f64) -> String {
    match (lo > min, hi < max) {
        (true, true) => format!("{what} from {lo} to {hi}"),
        (true, false) => format!("{what} of at least {lo}"),
        (false, true) => format!("{what} of at most {hi}"),
        (false, false) => what.to_owned(),
    }
}

/// What the project's rules test.
#[derive(Debug, Default, Clone)]
pub struct Tested {
    /// `(vertex, edge index)`.
    pub edges: HashSet<(usize, usize)>,
    /// `(enumeration vertex, value)`.
    pub values: HashSet<(usize, String)>,
    pub files: usize,
    pub missing_files: usize,
    pub rules: usize,
}

// ---------------------------------------------------------------------------
// Reading projects

fn parse_json(text: &str, dir: &Path) -> Result<Datamap, String> {
    let v: Value =
        serde_json::from_str(text).map_err(|e| format!("not a Visual Soar project: {e}"))?;
    let dm = v.get("datamap").ok_or("the project has no datamap")?;
    let verts = dm
        .get("vertices")
        .and_then(Value::as_array)
        .ok_or("the datamap has no vertices")?;
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, vx) in verts.iter().enumerate() {
        index.insert(json_id(vx.get("id")), i);
    }
    let mut vertices = Vec::with_capacity(verts.len());
    for vx in verts {
        vertices.push(json_vertex(vx, &index));
    }
    let root = *index
        .get(&json_id(dm.get("rootId")))
        .ok_or("the datamap's root is missing")?;
    let mut out = Datamap {
        project: PathBuf::new(),
        vertices,
        root,
        substates: Vec::new(),
        files: Vec::new(),
        actions: HashMap::new(),
    };
    if let Some(layout) = v.get("layout") {
        json_layout(layout, dir, root, root, 0, &index, &mut out);
    }
    Ok(out)
}

fn json_id(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn json_vertex(vx: &Value, index: &HashMap<String, usize>) -> Vertex {
    let kind_of = |vx: &Value| -> Kind {
        let num = |k: &str| vx.get(k).and_then(Value::as_f64);
        match vx.get("type").and_then(Value::as_str).unwrap_or("") {
            "SOAR_ID" => Kind::Id,
            "ENUMERATION" => Kind::Enum(
                vx.get("choices")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| c.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            "INTEGER" => Kind::Int(
                num("min").map_or(i64::MIN, |n| n as i64),
                num("max").map_or(i64::MAX, |n| n as i64),
            ),
            "FLOAT" => Kind::Float(
                num("min").unwrap_or(f64::NEG_INFINITY),
                num("max").unwrap_or(f64::INFINITY),
            ),
            "STRING" => Kind::String,
            _ => Kind::Any,
        }
    };
    let mut kind = kind_of(vx);
    if kind == Kind::Any
        && let Some(imported) = vx.get("importedVertex")
    {
        kind = kind_of(imported);
    }
    let edges = vx
        .get("outEdges")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some(Edge {
                        attr: e.get("name")?.as_str()?.to_owned(),
                        to: *index.get(&json_id(e.get("toId")))?,
                        comment: e.get("comment").and_then(Value::as_str).map(str::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Vertex { kind, edges }
}

/// Walks the layout: `folder` is the node's folder on disk, `state` the
/// datamap vertex its files are written for, `depth` 0 at the root.
fn json_layout(
    node: &Value,
    folder: &Path,
    state: usize,
    parent_state: usize,
    depth: usize,
    index: &HashMap<String, usize>,
    out: &mut Datamap,
) {
    let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
    let name = node.get("name").and_then(Value::as_str).unwrap_or("");
    let file = node.get("file").and_then(Value::as_str);
    let sub = node.get("folder").and_then(Value::as_str);
    let any_state = depth == 1 && ty == "FOLDER" && name == "all";
    if let Some(f) = file {
        out.files.push(ProjectFile {
            path: folder.join(f),
            state: (state != usize::MAX).then_some(state),
        });
    }
    let mut child_state = state;
    if ty.starts_with("HIGH_LEVEL")
        && let Some(v) = index.get(&json_id(node.get("dmId")))
    {
        out.substates.push(SubstateRoot {
            name: name.to_owned(),
            vertex: *v,
            parent: if state == usize::MAX {
                parent_state
            } else {
                state
            },
        });
        child_state = *v;
    }
    if any_state {
        child_state = usize::MAX;
    }
    let child_folder = sub.map_or(folder.to_path_buf(), |s| folder.join(s));
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for c in children {
            json_layout(c, &child_folder, child_state, state, depth + 1, index, out);
        }
    }
}

/// The older format: a `.vsa` operator tree naming a `.dm` file.
fn parse_vsa(text: &str, dir: &Path) -> Result<Datamap, String> {
    let mut lines = text.lines();
    let _version = lines.next();
    let dm_name = lines.next().ok_or("the .vsa file names no datamap")?.trim();
    let dm_path = dir.join(dm_name.trim_start_matches(['\\', '/']).replace('\\', "/"));
    let dm_text = std::fs::read_to_string(&dm_path)
        .map_err(|e| format!("could not read the datamap {}: {e}", dm_path.display()))?;
    let (vertices, index, root) = parse_dm(&dm_text)?;
    let mut out = Datamap {
        project: PathBuf::new(),
        vertices,
        root,
        substates: Vec::new(),
        files: Vec::new(),
        actions: HashMap::new(),
    };
    // id → (folder, state vertex, depth)
    let mut nodes: HashMap<String, (PathBuf, usize, usize)> = HashMap::new();
    for line in lines {
        let w: Vec<&str> = line.split([' ', '\t']).filter(|s| !s.is_empty()).collect();
        if w.len() < 3 || w[0] == "END" {
            continue;
        }
        if w[1] == "ROOT" {
            let folder = w.get(3).map_or(dir.to_path_buf(), |f| dir.join(f));
            nodes.insert(w[0].to_owned(), (folder, root, 0));
            continue;
        }
        let Some((folder, state, depth)) = nodes.get(w[1]).cloned() else {
            continue;
        };
        let (ty, name) = (w[2], w.get(3).copied().unwrap_or(""));
        let file_state = (state != usize::MAX).then_some(state);
        match ty {
            "FOLDER" => {
                let sub = folder.join(w.get(4).copied().unwrap_or(name));
                let s = if depth == 0 && name == "all" {
                    usize::MAX
                } else {
                    state
                };
                nodes.insert(w[0].to_owned(), (sub, s, depth + 1));
            }
            "HLOPERATOR" | "HLFOPERATOR" | "HLIOPERATOR" => {
                if let Some(f) = w.get(4) {
                    out.files.push(ProjectFile {
                        path: folder.join(f),
                        state: file_state,
                    });
                }
                let sub = folder.join(w.get(5).copied().unwrap_or(name));
                let v = w.get(6).and_then(|d| index.get(*d)).copied();
                if let Some(v) = v {
                    out.substates.push(SubstateRoot {
                        name: name.to_owned(),
                        vertex: v,
                        parent: file_state.unwrap_or(root),
                    });
                }
                nodes.insert(w[0].to_owned(), (sub, v.unwrap_or(state), depth + 1));
            }
            _ => {
                if let Some(f) = w.get(4) {
                    out.files.push(ProjectFile {
                        path: folder.join(f),
                        state: file_state,
                    });
                }
                nodes.insert(w[0].to_owned(), (folder, state, depth + 1));
            }
        }
    }
    Ok(out)
}

type DmParts = (Vec<Vertex>, HashMap<String, usize>, usize);

fn parse_dm(text: &str) -> Result<DmParts, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let count: usize = lines
        .next()
        .and_then(|l| l.parse().ok())
        .ok_or("the .dm file has no vertex count")?;
    let mut vertices = Vec::with_capacity(count);
    let mut index = HashMap::new();
    for _ in 0..count {
        let line = lines.next().ok_or("the .dm file ends early")?;
        let (id, kind) = dm_vertex(line);
        index.insert(id, vertices.len());
        vertices.push(Vertex {
            kind,
            edges: Vec::new(),
        });
    }
    let edges: usize = lines.next().and_then(|l| l.parse().ok()).unwrap_or(0);
    for _ in 0..edges {
        let Some(line) = lines.next() else { break };
        let w: Vec<&str> = line.split_whitespace().collect();
        if w.len() < 3 {
            continue;
        }
        if let (Some(&from), Some(&to)) = (index.get(w[0]), index.get(w[2])) {
            vertices[from].edges.push(Edge {
                attr: w[1].to_owned(),
                to,
                comment: None,
            });
        }
    }
    Ok((vertices, index, 0))
}

fn dm_vertex(line: &str) -> (String, Kind) {
    let w: Vec<&str> = line.split_whitespace().collect();
    let id = w.get(1).copied().unwrap_or("").to_owned();
    let n = |i: usize| w.get(i).and_then(|s| s.parse::<f64>().ok());
    let kind = match w.first().copied().unwrap_or("") {
        "SOAR_ID" => Kind::Id,
        "ENUMERATION" => Kind::Enum(
            w.iter()
                .skip(3)
                .map(|s| s.trim_matches('|').to_owned())
                .collect(),
        ),
        "INTEGER_RANGE" => Kind::Int(
            n(2).map_or(i64::MIN, |x| x as i64),
            n(3).map_or(i64::MAX, |x| x as i64),
        ),
        "INTEGER" => Kind::Int(i64::MIN, i64::MAX),
        "FLOAT_RANGE" => Kind::Float(
            n(2).unwrap_or(f64::NEG_INFINITY),
            n(3).unwrap_or(f64::INFINITY),
        ),
        "FLOAT" => Kind::Float(f64::NEG_INFINITY, f64::INFINITY),
        "STRING" => Kind::String,
        "FOREIGN" => {
            return (
                id,
                dm_vertex(&w.iter().skip(3).copied().collect::<Vec<_>>().join(" ")).1,
            );
        }
        _ => Kind::Any,
    };
    (id, kind)
}

/// The Visual Soar project for files sourced from `file`'s folder or the
/// nearest folder above it (`.vsa.json` before `.vsa`).
pub fn find_project(file: &Path) -> Option<PathBuf> {
    for dir in file.ancestors().skip(1).take(6) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let n = p.to_string_lossy();
                n.ends_with(".vsa.json") || n.ends_with(".vsa")
            })
            .collect();
        found.sort_by_key(|p| (!p.to_string_lossy().ends_with(".vsa.json"), p.clone()));
        if let Some(p) = found.into_iter().next() {
            return Some(p);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Reading rule conditions

/// One condition: its identifier variable and attribute tests.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Condition {
    pub is_state: bool,
    pub id: String,
    pub tests: Vec<AttrTest>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AttrTest {
    /// `^a.b.c` as `[a, b, c]`.
    pub path: Vec<String>,
    /// Variables the value binds.
    pub vars: Vec<String>,
    /// Constants the value is tested against (equality or `<< >>`).
    pub constants: Vec<String>,
}

/// The conditions of each `sp` rule in a file.
pub fn rule_conditions(text: &str) -> Vec<Vec<Condition>> {
    let toks = lex(text);
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == "sp" && toks.get(i + 1).is_some_and(|t| t == "{") {
            i += 3; // sp { name
            let mut conds = Vec::new();
            let mut depth = 0i32;
            while i < toks.len() && toks[i] != "-->" {
                let t = &toks[i];
                if t == "(" {
                    let (c, next) = condition(&toks, i + 1);
                    conds.push(c);
                    i = next;
                    continue;
                }
                if t == "{" {
                    depth += 1;
                } else if t == "}" {
                    depth -= 1;
                    if depth < 0 {
                        break;
                    }
                }
                i += 1;
            }
            out.push(conds);
            // Skip the actions, to the rule's closing brace.
            let mut level = 1i32;
            while i < toks.len() && level > 0 {
                match toks[i].as_str() {
                    "{" => level += 1,
                    "}" => level -= 1,
                    _ => {}
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

fn is_var(t: &str) -> bool {
    t.len() > 2 && t.starts_with('<') && t.ends_with('>') && t != "<=>" && t != "<<" && t != ">>"
}

fn is_predicate(t: &str) -> bool {
    matches!(t, "<>" | "<" | ">" | "<=" | ">=" | "<=>" | "=")
}

/// Reads one condition from after its `(`; returns it and the index after `)`.
fn condition(toks: &[String], mut i: usize) -> (Condition, usize) {
    let mut c = Condition::default();
    if toks.get(i).is_some_and(|t| t == "state" || t == "impasse") {
        c.is_state = true;
        i += 1;
    }
    // The identifier test: a variable, or `{ <v> ... }`.
    if toks.get(i).is_some_and(|t| t == "{") {
        while i < toks.len() && toks[i] != "}" {
            if is_var(&toks[i]) && c.id.is_empty() {
                c.id = toks[i].clone();
            }
            i += 1;
        }
        i += 1;
    } else if let Some(t) = toks.get(i) {
        c.id = t.clone();
        i += 1;
    }
    let mut current: Option<AttrTest> = None;
    let mut after_pred = false;
    let mut negated_pred = false;
    let mut in_disjunction = false;
    while i < toks.len() && toks[i] != ")" {
        let t = &toks[i];
        let attr = t.strip_prefix("-^").or_else(|| t.strip_prefix('^'));
        if let Some(a) = attr {
            if let Some(done) = current.take() {
                c.tests.push(done);
            }
            current = Some(AttrTest {
                path: a.split('.').map(str::to_owned).collect(),
                ..AttrTest::default()
            });
            after_pred = false;
        } else if let Some(test) = current.as_mut() {
            match t.as_str() {
                "<<" => in_disjunction = true,
                ">>" => in_disjunction = false,
                "{" | "}" | "+" | "-" => {}
                p if is_predicate(p) => {
                    after_pred = true;
                    negated_pred = p != "=";
                    continue_next(&mut i);
                    continue;
                }
                v if is_var(v) => {
                    if !after_pred {
                        test.vars.push(v.to_owned());
                    }
                }
                k => {
                    if !(after_pred && negated_pred) || in_disjunction {
                        test.constants.push(unquote(k));
                    }
                }
            }
            after_pred = false;
        }
        i += 1;
    }
    if let Some(done) = current.take() {
        c.tests.push(done);
    }
    (c, i + 1)
}

fn continue_next(i: &mut usize) {
    *i += 1;
}

fn unquote(s: &str) -> String {
    s.strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .unwrap_or(s)
        .to_owned()
}

/// Splits Soar source into tokens, dropping comments.
fn lex(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut line_start = true;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // `#` starts a comment at the start of a line or after whitespace or `;`.
        if ch == '#'
            && (line_start || i == 0 || chars[i - 1].is_whitespace() || chars[i - 1] == ';')
        {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        line_start = false;
        if ch == '"' {
            // A documentation string.
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if matches!(ch, '(' | ')' | '{' | '}') {
            out.push(ch.to_string());
            i += 1;
            continue;
        }
        let mut word = String::new();
        while i < chars.len() {
            let c = chars[i];
            if c == '|' {
                word.push(c);
                i += 1;
                while i < chars.len() && chars[i] != '|' {
                    word.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    word.push('|');
                    i += 1;
                }
                continue;
            }
            if c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}') {
                break;
            }
            word.push(c);
            i += 1;
        }
        // `-^attr` stays one token; a lone `-` negates.
        out.push(word);
    }
    out
}

// ---------------------------------------------------------------------------
// Checking an agent's working memory as it runs

/// Who made a WME.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Creator {
    /// A rule: one of those that fired in the wave that made it (the trace
    /// lists a wave's firings, then its preferences).
    Rules(Arc<Vec<String>>),
    /// The environment, on the input or output link.
    Environment,
    /// The architecture, or unknown: never flagged.
    Architecture,
}

#[derive(Debug, Clone)]
struct Live {
    timetag: u64,
    attr: String,
    value: String,
    creator: Creator,
    checked: bool,
}

/// A datamap problem, with every WME that showed it folded in.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// `attribute` (not in the datamap there) or `value` (does not fit).
    pub kind: &'static str,
    /// Where: the identifier's place, such as `top state ^io.input-link`.
    pub path: String,
    pub attr: String,
    /// Values seen (up to five).
    pub values: Vec<String>,
    /// What the datamap expects, for value problems.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// Rules that made such WMEs (up to five).
    pub rules: Vec<String>,
    /// Whether the environment made some (input or output link).
    pub environment: bool,
    pub count: u64,
    pub first_decision: u64,
    pub last_decision: u64,
    /// The latest WME that showed it.
    pub example: Wme,
}

const MAX_ISSUES: usize = 500;
const MAX_LISTED: usize = 5;

/// Follows one agent's trace and checks its working memory.
#[derive(Debug, Clone)]
pub struct Checker {
    /// Candidate datamap vertices of each identifier.
    ids: HashMap<String, BTreeSet<usize>>,
    /// Where each identifier was first placed, for messages.
    paths: HashMap<String, String>,
    wm: HashMap<String, Vec<Live>>,
    io_ids: HashSet<String>,
    states: Vec<String>,
    operators: Vec<Option<String>>,
    /// Rules fired in the current wave, and the WMEs their preferences make.
    wave: Arc<Vec<String>>,
    prefs: HashSet<(String, String, String)>,
    decision: u64,
    issues: Vec<Issue>,
    issue_index: HashMap<(&'static str, String, String), usize>,
    /// `(vertex, edge index)` of attributes created.
    pub created: HashSet<(usize, usize)>,
    /// `(enumeration vertex, value)` seen.
    pub seen_values: HashSet<(usize, String)>,
    pub checked: u64,
    /// Substates with no datamap of their own, by impasse or operator.
    pub unmapped: BTreeSet<String>,
    /// Set until [`Checker::seed`] has read working memory.
    pub needs_seed: bool,
}

impl Default for Checker {
    fn default() -> Self {
        Self::new()
    }
}

impl Checker {
    pub fn new() -> Self {
        Self {
            ids: HashMap::new(),
            paths: HashMap::new(),
            wm: HashMap::new(),
            io_ids: HashSet::new(),
            states: Vec::new(),
            operators: Vec::new(),
            wave: Arc::new(Vec::new()),
            prefs: HashSet::new(),
            decision: 0,
            issues: Vec::new(),
            issue_index: HashMap::new(),
            created: HashSet::new(),
            seen_values: HashSet::new(),
            checked: 0,
            unmapped: BTreeSet::new(),
            needs_seed: true,
        }
    }

    /// The decision it last saw.
    pub fn decision(&self) -> u64 {
        self.decision
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Forgets issues and coverage, keeping what it knows of working memory.
    pub fn clear_findings(&mut self) {
        self.issues.clear();
        self.issue_index.clear();
        self.created.clear();
        self.seen_values.clear();
        self.checked = 0;
        self.unmapped.clear();
    }

    /// Starts again from working memory as it is now (after loading, or an
    /// `init-soar`); issues and coverage are kept. WMEs already there are
    /// placed and counted as created but not flagged: who made them is unknown.
    pub fn seed(&mut self, dm: &Datamap, wmes: &[Wme], stack: &[GoalState], decision: u64) {
        self.ids.clear();
        self.paths.clear();
        self.wm.clear();
        self.io_ids.clear();
        self.prefs.clear();
        self.wave = Arc::new(Vec::new());
        self.decision = decision;
        self.needs_seed = false;
        self.states = stack.iter().map(|g| g.id.clone()).collect();
        self.operators = stack
            .iter()
            .map(|g| g.operator.as_ref().map(|o| o.name.clone()))
            .collect();
        for w in wmes {
            self.wm.entry(w.id.clone()).or_default().push(Live {
                timetag: w.timetag,
                attr: w.attr.clone(),
                value: w.value.clone(),
                creator: Creator::Architecture,
                checked: false,
            });
        }
        // The io links, from the top state down.
        let top = stack.first().map_or("S1".to_owned(), |g| g.id.clone());
        let mut todo: Vec<String> = self
            .wm
            .get(&top)
            .into_iter()
            .flatten()
            .filter(|l| l.attr == "io" && is_identifier(&l.value))
            .map(|l| l.value.clone())
            .collect();
        while let Some(id) = todo.pop() {
            if self.io_ids.insert(id.clone()) {
                todo.extend(
                    self.wm
                        .get(&id)
                        .into_iter()
                        .flatten()
                        .filter(|l| is_identifier(&l.value))
                        .map(|l| l.value.clone()),
                );
            }
        }
        self.place(dm, &top, [dm.root].into(), "top state".to_owned());
        for (i, g) in stack.iter().enumerate().skip(1) {
            let impasse = g.impasse.clone().unwrap_or_default();
            let op = stack[i - 1].operator.as_ref().map(|o| o.name.as_str());
            self.place_state(dm, &g.id, &stack[i - 1].id, &impasse, op);
        }
    }

    /// Follows one trace item.
    pub fn observe(&mut self, dm: &Datamap, item: &TraceItem, decision: u64) {
        self.decision = decision;
        match item.kind() {
            TraceKind::Phase => self.new_wave(),
            TraceKind::Subphase if item.text.contains("Firing") => self.new_wave(),
            TraceKind::Decision => {
                let depth = item.depth.unwrap_or(1).max(1) as usize;
                if let Some(op) = &item.operator {
                    self.operators.resize(depth, None);
                    self.operators[depth - 1] = Some(op.name.clone());
                }
            }
            TraceKind::State => {
                let depth = item.depth.unwrap_or(2).max(2) as usize;
                let Some(id) = item.state.clone() else { return };
                self.states.truncate(depth - 1);
                self.operators.resize(depth - 1, None);
                let superstate = self
                    .states
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "S1".to_owned());
                let impasse = impasse_of(&item.text);
                let op = self.operators.get(depth - 2).cloned().flatten();
                self.states.push(id.clone());
                self.place_state(dm, &id, &superstate, &impasse, op.as_deref());
            }
            TraceKind::Firing => {
                if let Some(rule) = &item.rule {
                    Arc::make_mut(&mut self.wave).push(rule.clone());
                }
            }
            TraceKind::Preference => {
                if let Some(key) = preference_wme(&item.text) {
                    self.prefs.insert(key);
                }
            }
            TraceKind::WmeAdd => {
                if let Some(w) = &item.wme {
                    self.add(dm, &w.id, &w.attr, &w.value, w.timetag);
                }
            }
            TraceKind::WmeRemove => {
                if let Some(w) = &item.wme
                    && let Some(list) = self.wm.get_mut(&w.id)
                {
                    list.retain(|l| l.timetag != w.timetag);
                }
            }
            _ => {}
        }
    }

    fn new_wave(&mut self) {
        if !self.wave.is_empty() {
            self.wave = Arc::new(Vec::new());
        }
        self.prefs.clear();
    }

    fn place_state(
        &mut self,
        dm: &Datamap,
        id: &str,
        superstate: &str,
        impasse: &str,
        op: Option<&str>,
    ) {
        let sup = self.ids.get(superstate).cloned().unwrap_or_default();
        match dm.substate_for(impasse, op, &sup) {
            Some(v) => {
                let label = match (impasse, op) {
                    ("operator no-change", Some(o)) => format!("{o} substate"),
                    _ => format!("{impasse} substate"),
                };
                self.place(dm, id, [v].into(), label);
            }
            None => {
                self.unmapped.insert(match (impasse, op) {
                    ("operator no-change", Some(o)) => format!("{o} (operator no-change)"),
                    _ => impasse.to_owned(),
                });
            }
        }
    }

    fn add(&mut self, dm: &Datamap, id: &str, attr: &str, value: &str, timetag: u64) {
        let made = self
            .prefs
            .contains(&(id.to_owned(), attr.to_owned(), value.to_owned()));
        let creator = match made {
            true if !self.wave.is_empty() => Creator::Rules(self.wave.clone()),
            _ if self.io_ids.contains(id) => Creator::Environment,
            _ => Creator::Architecture,
        };
        if is_identifier(value)
            && (self.io_ids.contains(id)
                || attr == "io" && self.states.first().is_some_and(|s| s == id))
        {
            self.io_ids.insert(value.to_owned());
        }
        self.wm.entry(id.to_owned()).or_default().push(Live {
            timetag,
            attr: attr.to_owned(),
            value: value.to_owned(),
            creator,
            checked: false,
        });
        if self.ids.get(id).is_some_and(|v| !v.is_empty()) {
            let verts = self.ids[id].clone();
            let idx = self.wm[id].len() - 1;
            self.check(dm, id, idx, &verts);
        }
    }

    /// Gives `id` more candidate vertices, then checks its WMEs.
    fn place(&mut self, dm: &Datamap, id: &str, verts: BTreeSet<usize>, path: String) {
        let mut todo = vec![(id.to_owned(), verts, path)];
        while let Some((id, verts, path)) = todo.pop() {
            let entry = self.ids.entry(id.clone()).or_default();
            let new: BTreeSet<usize> = verts.difference(entry).copied().collect();
            if new.is_empty() {
                continue;
            }
            entry.extend(new.iter().copied());
            let all = entry.clone();
            self.paths.entry(id.clone()).or_insert(path);
            let n = self.wm.get(&id).map_or(0, Vec::len);
            for i in 0..n {
                // A WME checked before is only placed under the new vertices.
                let first = !self.wm[&id][i].checked;
                let against = if first { all.clone() } else { new.clone() };
                todo.extend(self.check_one(dm, &id, i, &against, first));
            }
        }
    }

    fn check(&mut self, dm: &Datamap, id: &str, idx: usize, verts: &BTreeSet<usize>) {
        let more = self.check_one(dm, id, idx, verts, true);
        for (child, v, path) in more {
            self.place(dm, &child, v, path);
        }
    }

    /// Checks one WME against `verts`; returns identifiers to place.
    fn check_one(
        &mut self,
        dm: &Datamap,
        id: &str,
        idx: usize,
        verts: &BTreeSet<usize>,
        flag: bool,
    ) -> Vec<(String, BTreeSet<usize>, String)> {
        let live = self.wm[id][idx].clone();
        if flag {
            self.wm.get_mut(id).unwrap()[idx].checked = true;
            self.checked += 1;
        }
        let mut targets: Vec<(usize, usize)> = Vec::new();
        for &v in verts {
            for (k, e) in dm.vertices[v].edges.iter().enumerate() {
                if e.attr == live.attr {
                    targets.push((v, k));
                }
            }
        }
        let flaggable = flag && live.creator != Creator::Architecture;
        if targets.is_empty() {
            if flaggable {
                self.flag(dm, id, &live, "attribute", None);
            }
            return Vec::new();
        }
        let fitting: Vec<(usize, usize)> = targets
            .iter()
            .copied()
            .filter(|&(v, k)| dm.fits(dm.vertices[v].edges[k].to, &live.value))
            .collect();
        if fitting.is_empty() {
            if flaggable {
                // Enumerations are merged into one list of values.
                let mut choices: Vec<String> = Vec::new();
                let mut expected: Vec<String> = Vec::new();
                for &(v, k) in &targets {
                    let to = dm.vertices[v].edges[k].to;
                    match &dm.vertices[to].kind {
                        Kind::Enum(c) => choices.extend(c.iter().cloned()),
                        _ => expected.push(dm.describe(to)),
                    }
                }
                choices.sort();
                choices.dedup();
                if !choices.is_empty() {
                    expected.push(format!("one of {}", choices.join(", ")));
                }
                expected.sort();
                expected.dedup();
                self.flag(dm, id, &live, "value", Some(expected.join(" or ")));
            }
            return Vec::new();
        }
        let mut child = BTreeSet::new();
        for (v, k) in fitting {
            self.created.insert((v, k));
            let to = dm.vertices[v].edges[k].to;
            match &dm.vertices[to].kind {
                Kind::Enum(_) => {
                    self.seen_values.insert((to, live.value.clone()));
                }
                Kind::Id => {
                    child.insert(to);
                }
                _ => {}
            }
        }
        // Narrow an identifier's candidates once its ^name is known, as for
        // operators, whose datamap entries differ only by name.
        if live.attr == "name" && verts.len() > 1 && flag {
            let keep: BTreeSet<usize> = verts
                .iter()
                .copied()
                .filter(|&v| {
                    dm.vertices[v]
                        .edges
                        .iter()
                        .any(|e| e.attr == "name" && dm.fits(e.to, &live.value))
                })
                .collect();
            if !keep.is_empty() {
                self.ids.insert(id.to_owned(), keep);
            }
        }
        if child.is_empty() || !is_identifier(&live.value) {
            return Vec::new();
        }
        let base = self.paths.get(id).cloned().unwrap_or_else(|| id.to_owned());
        vec![(live.value.clone(), child, extend_path(&base, &live.attr))]
    }

    fn flag(
        &mut self,
        dm: &Datamap,
        id: &str,
        live: &Live,
        kind: &'static str,
        expected: Option<String>,
    ) {
        let path = self.paths.get(id).cloned().unwrap_or_else(|| id.to_owned());
        let key = (kind, path.clone(), live.attr.clone());
        let example = Wme {
            timetag: live.timetag,
            id: id.to_owned(),
            attr: live.attr.clone(),
            value: live.value.clone(),
            acceptable: false,
        };
        let i = match self.issue_index.get(&key) {
            Some(&i) => i,
            None => {
                if self.issues.len() >= MAX_ISSUES {
                    return;
                }
                self.issues.push(Issue {
                    kind,
                    path,
                    attr: live.attr.clone(),
                    values: Vec::new(),
                    expected,
                    rules: Vec::new(),
                    environment: false,
                    count: 0,
                    first_decision: self.decision,
                    last_decision: self.decision,
                    example: example.clone(),
                });
                self.issue_index.insert(key, self.issues.len() - 1);
                self.issues.len() - 1
            }
        };
        let issue = &mut self.issues[i];
        issue.count += 1;
        issue.last_decision = self.decision;
        issue.example = example;
        if issue.values.len() < MAX_LISTED && !issue.values.contains(&live.value) {
            issue.values.push(live.value.clone());
        }
        match &live.creator {
            Creator::Rules(fired) => {
                for r in dm.makers(fired, &live.attr, &live.value) {
                    if issue.rules.len() < MAX_LISTED && !issue.rules.contains(&r) {
                        issue.rules.push(r);
                    }
                }
            }
            Creator::Environment => issue.environment = true,
            Creator::Architecture => {}
        }
    }
}

fn extend_path(base: &str, attr: &str) -> String {
    if base.ends_with("state") {
        format!("{base} ^{attr}")
    } else {
        format!("{base}.{attr}")
    }
}

/// The impasse in `==>S: S2 (operator no-change)`.
fn impasse_of(text: &str) -> String {
    match (text.rfind('('), text.rfind(')')) {
        (Some(a), Some(b)) if a < b => text[a + 1..b].to_owned(),
        _ => String::new(),
    }
}

/// The WME a preference line `(S1 ^operator O1 +)` would make.
fn preference_wme(text: &str) -> Option<(String, String, String)> {
    let inner = text.trim().strip_prefix('(')?;
    let inner = &inner[..inner.rfind(')')?];
    let mut w = inner.split_whitespace();
    let id = w.next()?.to_owned();
    let attr = w.next()?.strip_prefix('^')?.to_owned();
    let value = w.next()?;
    Some((id, attr, unquote(value)))
}

// ---------------------------------------------------------------------------
// Coverage

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoverageEntry {
    /// Such as `top state ^io.input-link.block`.
    pub path: String,
    pub created: bool,
    pub tested: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// For enumerations: values never seen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unseen_values: Vec<String>,
    /// For enumerations: values rules test that were never seen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tested_unseen: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub attributes: usize,
    pub created: usize,
    pub tested: usize,
    pub never_created: Vec<CoverageEntry>,
    pub created_not_tested: Vec<CoverageEntry>,
    pub tested_not_created: Vec<CoverageEntry>,
    pub unseen_values: Vec<CoverageEntry>,
    pub rules: usize,
    pub files: usize,
    pub missing_files: usize,
}

const MAX_COVERAGE: usize = 400;

/// Each datamap attribute reachable from the state vertices, by its first
/// path; memory links and the state's own links are left out.
pub fn coverage(dm: &Datamap, check: &Checker, tested: &Tested) -> Coverage {
    let mut out = Coverage {
        attributes: 0,
        created: 0,
        tested: 0,
        never_created: Vec::new(),
        created_not_tested: Vec::new(),
        tested_not_created: Vec::new(),
        unseen_values: Vec::new(),
        rules: tested.rules,
        files: tested.files,
        missing_files: tested.missing_files,
    };
    let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();
    let mut visited: HashSet<usize> = HashSet::new();
    let mut queue: std::collections::VecDeque<(usize, String)> = std::collections::VecDeque::new();
    queue.push_back((dm.root, "top state".to_owned()));
    for s in &dm.substates {
        queue.push_back((s.vertex, format!("{} substate", s.name)));
    }
    while let Some((v, path)) = queue.pop_front() {
        if !visited.insert(v) {
            continue;
        }
        for (k, e) in dm.vertices[v].edges.iter().enumerate() {
            if ARCHITECTURE_ATTRS.contains(&e.attr.as_str()) || !seen_edges.insert((v, k)) {
                continue;
            }
            let here = extend_path(&path, &dm.edge_label(e));
            out.attributes += 1;
            let created = check.created.contains(&(v, k));
            let is_tested = tested.edges.contains(&(v, k));
            out.created += usize::from(created);
            out.tested += usize::from(is_tested);
            let mut entry = CoverageEntry {
                path: here.clone(),
                created,
                tested: is_tested,
                comment: e.comment.clone(),
                unseen_values: Vec::new(),
                tested_unseen: Vec::new(),
            };
            if let Kind::Enum(choices) = &dm.vertices[e.to].kind
                && created
            {
                for c in choices {
                    if !check.seen_values.contains(&(e.to, c.clone())) {
                        entry.unseen_values.push(c.clone());
                        if tested.values.contains(&(e.to, c.clone())) {
                            entry.tested_unseen.push(c.clone());
                        }
                    }
                }
            }
            let list = match (created, is_tested) {
                (false, false) => Some(&mut out.never_created),
                (true, false) => Some(&mut out.created_not_tested),
                (false, true) => Some(&mut out.tested_not_created),
                (true, true) => None,
            };
            if let Some(list) = list
                && list.len() < MAX_COVERAGE
            {
                list.push(entry.clone());
            }
            if !entry.unseen_values.is_empty() && out.unseen_values.len() < MAX_COVERAGE {
                out.unseen_values.push(entry);
            }
            if dm.vertices[e.to].kind == Kind::Id {
                queue.push_back((e.to, here));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{OperatorRef, WmeRef};

    const PROJECT: &str = r#"{
      "version": "6",
      "datamap": {
        "rootId": "1",
        "vertices": [
          {"id": "1", "type": "SOAR_ID", "outEdges": [
            {"name": "io", "toId": "2"}, {"name": "operator", "toId": "5"},
            {"name": "operator", "toId": "9"},
            {"name": "count", "toId": "6"}, {"name": "mode", "toId": "7", "comment": "what it does now"},
            {"name": "superstate", "toId": "8"}, {"name": "type", "toId": "7"}]},
          {"id": "2", "type": "SOAR_ID", "outEdges": [{"name": "input-link", "toId": "3"}, {"name": "output-link", "toId": "4"}]},
          {"id": "3", "type": "SOAR_ID", "outEdges": [{"name": "x", "toId": "6"}]},
          {"id": "4", "type": "SOAR_ID"},
          {"id": "5", "type": "SOAR_ID", "outEdges": [{"name": "name", "toId": "10"}]},
          {"id": "6", "type": "INTEGER", "min": 0, "max": 10},
          {"id": "7", "type": "ENUMERATION", "choices": ["state", "go", "wait"]},
          {"id": "8", "type": "ENUMERATION", "choices": ["nil"]},
          {"id": "9", "type": "SOAR_ID", "outEdges": [{"name": "name", "toId": "11"}, {"name": "target", "toId": "6"}]},
          {"id": "10", "type": "ENUMERATION", "choices": ["wait"]},
          {"id": "11", "type": "ENUMERATION", "choices": ["move"]},
          {"id": "12", "type": "SOAR_ID", "outEdges": [{"name": "superstate", "toId": "1"}, {"name": "step", "toId": "6"}]}
        ]
      },
      "layout": {"type": "OPERATOR_ROOT", "name": "t", "id": "a", "folder": "t", "children": [
        {"type": "OPERATOR", "name": "wait", "id": "b", "file": "wait.soar"},
        {"type": "HIGH_LEVEL_OPERATOR", "name": "move", "id": "c", "file": "move.soar", "folder": "move", "dmId": "12",
         "children": [{"type": "OPERATOR", "name": "step", "id": "d", "file": "step.soar"}]},
        {"type": "FOLDER", "name": "all", "id": "e", "folder": "all", "children": [
          {"type": "FILE", "name": "x", "id": "f", "file": "x.soar"}]}
      ]}
    }"#;

    fn dm() -> Datamap {
        let mut d = parse_json(PROJECT, Path::new("/p")).unwrap();
        d.project = "/p/t.vsa.json".into();
        d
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

    fn add(id: &str, attr: &str, value: &str, t: u64) -> TraceItem {
        TraceItem {
            wme: Some(WmeRef {
                timetag: t,
                id: id.into(),
                attr: attr.into(),
                value: value.into(),
                acceptable: false,
            }),
            ..TraceItem::new(TraceKind::WmeAdd, "")
        }
    }

    fn seeded() -> (Datamap, Checker) {
        let d = dm();
        let mut c = Checker::new();
        let stack = vec![GoalState {
            id: "S1".into(),
            depth: 1,
            impasse: None,
            operator: None,
            start_decision: None,
            trace_index: None,
        }];
        c.seed(
            &d,
            &[
                wme(1, "S1", "io", "I1"),
                wme(2, "I1", "input-link", "I2"),
                wme(3, "I1", "output-link", "I3"),
                wme(4, "S1", "superstate", "nil"),
            ],
            &stack,
            0,
        );
        (d, c)
    }

    #[test]
    fn reads_the_layout() {
        let d = dm();
        assert_eq!(d.root, 0);
        assert_eq!(d.substates.len(), 1);
        assert_eq!(d.substates[0].name, "move");
        let files: Vec<(String, Option<usize>)> = d
            .files
            .iter()
            .map(|f| (f.path.to_string_lossy().into_owned(), f.state))
            .collect();
        let sub = d.substates[0].vertex;
        assert_eq!(
            files,
            vec![
                ("/p/t/wait.soar".into(), Some(0)),
                ("/p/t/move.soar".into(), Some(0)),
                ("/p/t/move/step.soar".into(), Some(sub)),
                ("/p/t/all/x.soar".into(), None),
            ]
        );
    }

    #[test]
    fn flags_unknown_attributes_and_bad_values_with_their_rules() {
        let (d, mut c) = seeded();
        let firing = TraceItem::firing("bad*rule", false);
        c.observe(&d, &TraceItem::phase("apply"), 1);
        c.observe(&d, &firing, 1);
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S1 ^colour red +)"),
            1,
        );
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S1 ^count 42 +) :O"),
            1,
        );
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S1 ^mode go +)"),
            1,
        );
        c.observe(&d, &add("S1", "colour", "red", 10), 1);
        c.observe(&d, &add("S1", "count", "42", 11), 1);
        c.observe(&d, &add("S1", "mode", "go", 12), 1);
        // Input: a bad value from the environment.
        c.observe(&d, &add("I2", "x", "far", 13), 2);
        let issues = c.issues();
        assert_eq!(issues.len(), 3, "{issues:?}");
        assert_eq!(issues[0].kind, "attribute");
        assert_eq!(issues[0].path, "top state");
        assert_eq!(issues[0].attr, "colour");
        assert_eq!(issues[0].rules, vec!["bad*rule"]);
        assert_eq!(issues[1].kind, "value");
        assert_eq!(
            issues[1].expected.as_deref(),
            Some("an integer from 0 to 10")
        );
        assert_eq!(issues[2].path, "top state ^io.input-link");
        assert!(issues[2].environment);
        assert!(issues[2].rules.is_empty());
    }

    #[test]
    fn architecture_wmes_are_not_flagged() {
        let (d, mut c) = seeded();
        c.observe(&d, &add("S1", "epmem", "E1", 20), 1);
        assert!(c.issues().is_empty());
    }

    #[test]
    fn children_added_before_their_parent_are_checked_once_placed() {
        let (d, mut c) = seeded();
        c.observe(&d, &TraceItem::firing("make*op", false), 1);
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(O1 ^name move +)"),
            1,
        );
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(O1 ^target 99 +)"),
            1,
        );
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S1 ^operator O1 +)"),
            1,
        );
        c.observe(&d, &add("O1", "name", "move", 30), 1);
        c.observe(&d, &add("O1", "target", "99", 31), 1);
        assert!(c.issues().is_empty());
        c.observe(&d, &add("S1", "operator", "O1", 32), 1);
        let issues = c.issues();
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].path, "top state ^operator");
        assert_eq!(issues[0].attr, "target");
    }

    #[test]
    fn substates_use_their_operators_datamap() {
        let (d, mut c) = seeded();
        c.observe(
            &d,
            &TraceItem {
                depth: Some(1),
                operator: Some(OperatorRef {
                    id: "O1".into(),
                    name: "move".into(),
                }),
                ..TraceItem::new(TraceKind::Decision, "")
            },
            1,
        );
        c.observe(&d, &TraceItem::state(2, 2, "S2", "operator no-change"), 2);
        c.observe(&d, &TraceItem::firing("move*step", false), 2);
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S2 ^step 3 +)"),
            2,
        );
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S2 ^count 3 +)"),
            2,
        );
        c.observe(&d, &add("S2", "step", "3", 40), 2);
        c.observe(&d, &add("S2", "count", "3", 41), 2);
        assert_eq!(c.issues().len(), 1);
        assert_eq!(c.issues()[0].path, "move substate");
        assert_eq!(c.issues()[0].attr, "count");
        // A tie has no datamap here.
        c.observe(&d, &TraceItem::state(3, 3, "S3", "operator tie"), 3);
        assert!(c.unmapped.contains("operator tie"));
    }

    #[test]
    fn reads_conditions() {
        let conds = rule_conditions(
            "# comment\nsp {a*b \"doc\" :o-support\n (state <s> ^io.input-link <il> -^done ^mode << go wait >>)\n (<il> ^x { <x> <> 3 })\n -(<s> ^count 5)\n-->\n (<s> ^mode go)}\n",
        );
        assert_eq!(conds.len(), 1);
        let c = &conds[0];
        assert_eq!(c.len(), 3);
        assert!(c[0].is_state);
        assert_eq!(c[0].id, "<s>");
        assert_eq!(c[0].tests[0].path, vec!["io", "input-link"]);
        assert_eq!(c[0].tests[0].vars, vec!["<il>"]);
        assert_eq!(c[0].tests[1].path, vec!["done"]);
        assert_eq!(c[0].tests[2].constants, vec!["go", "wait"]);
        assert_eq!(c[1].tests[0].vars, vec!["<x>"]);
        assert!(c[1].tests[0].constants.is_empty());
        assert_eq!(c[2].tests[0].constants, vec!["5"]);
    }

    #[test]
    fn coverage_lists_what_was_never_created_or_tested() {
        let (d, mut c) = seeded();
        c.observe(&d, &TraceItem::firing("r", false), 1);
        c.observe(
            &d,
            &TraceItem::new(TraceKind::Preference, "(S1 ^mode go +)"),
            1,
        );
        c.observe(&d, &add("S1", "mode", "go", 50), 1);
        let mut tested = Tested::default();
        let conds =
            rule_conditions("sp {t (state <s> ^count 3 ^io.input-link.x <x>) --> (<s> ^a b)}");
        d.test_conditions(&conds[0], &[d.root], &mut tested);
        let cov = coverage(&d, &c, &tested);
        let paths = |l: &[CoverageEntry]| l.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        assert!(paths(&cov.created_not_tested).contains(&"top state ^mode".to_owned()));
        assert!(paths(&cov.tested_not_created).contains(&"top state ^count".to_owned()));
        assert!(paths(&cov.tested_not_created).contains(&"top state ^io.input-link.x".to_owned()));
        assert!(paths(&cov.never_created).contains(&"move substate ^step".to_owned()));
        let mode = cov
            .unseen_values
            .iter()
            .find(|e| e.path == "top state ^mode")
            .unwrap();
        assert_eq!(mode.unseen_values, vec!["state", "wait"]);
        assert_eq!(mode.comment.as_deref(), Some("what it does now"));
    }

    #[test]
    fn reads_the_older_format() {
        let dir = std::env::temp_dir().join(format!("dm-old-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("A")).unwrap();
        std::fs::write(
            dir.join("A.vsa"),
            "VERSION 4\n\\A\\A.dm\n0\tROOT A A 1\n1\t0\tOPERATOR init init.soar 2\n2\t0\tHLOPERATOR go go.soar go 4 3\n3\t2\tOPERATOR sub sub.soar 4\nEND\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("A").join("A.dm"),
            "6\nSOAR_ID 0\nSOAR_ID 1\nENUMERATION 2 2 a b\nINTEGER_RANGE 3 0 5\nSOAR_ID 4\nFLOAT 5\n4\n0 io 1\n0 mode 2\n4 n 3\n4 f 5\n",
        )
        .unwrap();
        let d = Datamap::load(&dir.join("A.vsa")).unwrap();
        assert_eq!(d.vertices.len(), 6);
        assert_eq!(d.vertices[2].kind, Kind::Enum(vec!["a".into(), "b".into()]));
        assert_eq!(d.vertices[3].kind, Kind::Int(0, 5));
        assert_eq!(d.substates[0].name, "go");
        assert_eq!(d.substates[0].vertex, 4);
        assert_eq!(d.files[2].path, dir.join("A").join("go").join("sub.soar"));
        assert_eq!(d.files[2].state, Some(4));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
