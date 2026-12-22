//! Rule requests (stage 3).
//!
//! | Request | Does |
//! | --- | --- |
//! | `soar/rules` `{threadId}` | every rule with kind, role, file, line and firing count |
//! | `soar/rule` `{threadId, name}` | one rule: text, source, match counts with the failing condition and closest WMEs, instantiations with bindings, firing history, breakpoint |
//! | `soar/whyNot` `{threadId, pattern}` | rules whose actions could make a WME like `(J2 ^contents 1)`, with how far each matches |
//! | `soar/ruleEdit` `{threadId, text, writeToFile}` | enters `sp {...}` in the kernel and, if asked, replaces the rule in its source file |
//! | `soar/ruleBreak` `{threadId, name, enable}` | stops the run when the rule fires (`production break`) |
//! | `soar/openInEditor` `{name? , file?, line?, visualSoar?}` | opens Visual Soar on the project holding the rule's file, or the file in the system editor |

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::protocol::Request;
use crate::rules::{
    self, RULE_KINDS, RuleInfo, SourceSpan, lacks_filename_option, parse_firing_counts,
    parse_matches, parse_pattern, parse_rule_list, parse_rule_names, replace_rule, role_of,
    rule_name_of, scan_rules, split_rules,
};
use crate::trace::TraceKind;

/// The most rules a why-not query checks matches for.
const MAX_WHY_NOT: usize = 25;
/// The most firings a rule's history returns (the latest).
const MAX_HISTORY: usize = 1_000;

/// Rules found in one source file, kept while the file is unchanged.
pub(super) struct ScannedFile {
    modified: Option<SystemTime>,
    rules: Vec<(String, SourceSpan)>,
}

impl Session {
    /// Handles the rule requests; `None` for any other command.
    pub(super) fn rule_request(&self, req: &Request) -> Option<Outcome> {
        let args = &req.arguments;
        let name_arg = || {
            args.get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace))
                .ok_or_else(|| format!("{} needs a rule name", req.command))
        };
        Some(match req.command.as_str() {
            "soar/rules" => self.rules_list(req),
            "soar/rule" => name_arg().and_then(|n| self.rule_detail(req, n)),
            "soar/whyNot" => self.why_not(req),
            "soar/ruleEdit" => self.rule_edit(req),
            "soar/ruleBreak" => name_arg().and_then(|n| {
                let (_, agent) = self.agent_arg(req)?;
                let enable = args.get("enable").and_then(Value::as_bool).unwrap_or(true);
                let flag = if enable { "--set" } else { "--clear" };
                self.checked(&agent, &format!("production break {flag} {n}"))?;
                Ok(json!({ "name": n, "breakpoint": enable }))
            }),
            "soar/openInEditor" => self.open_in_editor(req),
            _ => return None,
        })
    }

    /// Runs a command and fails with its text if the kernel reports an error.
    pub(super) fn checked(&self, agent: &str, command: &str) -> Result<String, String> {
        let out = self
            .adapter()?
            .execute(agent, command)
            .map_err(|e| e.to_string())?;
        if out.is_error {
            Err(out.text.trim().to_owned())
        } else {
            Ok(out.text)
        }
    }

    /// Where a rule stands in its file, scanning the file if it changed.
    fn locate(&self, file: &str, name: &str) -> Option<SourceSpan> {
        let modified = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        let mut state = self.shared.state.lock().unwrap();
        let fresh = state
            .scanned
            .get(file)
            .is_some_and(|s| s.modified.is_some() && s.modified == modified);
        if !fresh {
            let text = std::fs::read_to_string(file).ok()?;
            state.scanned.insert(
                file.to_owned(),
                ScannedFile {
                    modified,
                    rules: scan_rules(&text),
                },
            );
        }
        state.scanned[file]
            .rules
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| *s)
    }

    /// The file a rule came from: as the kernel says, or as the debugger
    /// remembers it for a rule since edited at the prompt.
    fn rule_file(&self, name: &str, kernel_says: Option<String>) -> Option<String> {
        let mut state = self.shared.state.lock().unwrap();
        match kernel_says {
            Some(f) => {
                state.rule_files.insert(name.to_owned(), f.clone());
                Some(f)
            }
            None => state.rule_files.get(name).cloned(),
        }
    }

    /// `print --filename <rest>`, or `print <rest>` on a kernel whose `print`
    /// has no `--filename` (Soar-Rust). The flag says
    /// whether the kernel named files. (Such kernels answer with a
    /// warning, which is not an error, so the text is checked too.)
    fn print_with_files(&self, agent: &str, rest: &str) -> Result<(String, bool), String> {
        match self.checked(agent, &format!("print --filename {rest}")) {
            Ok(text) if !lacks_filename_option(&text) => Ok((text, true)),
            Err(e) if !lacks_filename_option(&e) => Err(e),
            _ => Ok((self.checked(agent, &format!("print {rest}"))?, false)),
        }
    }

    /// Rules' files as read from the files sourced through the debugger,
    /// for a kernel that cannot name them.
    fn files_from_sources(&self) -> HashMap<String, String> {
        let sourced = self.shared.state.lock().unwrap().sourced.clone();
        rules::rules_in_sources(&sourced)
    }

    /// The first line of `print --filename <rule>` names the file; the
    /// rest is the rule. On a kernel without file names, the whole text is
    /// the rule and the file is looked for in the sourced files.
    fn print_rule_with_file(
        &self,
        agent: &str,
        name: &str,
    ) -> Result<(Option<String>, String), String> {
        let (printed, named) = self.print_with_files(agent, name)?;
        if !named {
            return Ok((self.files_from_sources().remove(name), printed));
        }
        let (first, rest) = printed.split_once('\n').unwrap_or((&printed, ""));
        match first.trim().strip_prefix("# source file:") {
            Some(f) => {
                let f = f.trim();
                let file = (!f.is_empty() && f != "_unknown_").then(|| f.to_owned());
                Ok((file, rest.to_owned()))
            }
            None => Ok((None, printed)),
        }
    }

    fn rules_list(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let counts = parse_firing_counts(&self.checked(&agent, "firing-counts")?);
        let mut out: Vec<RuleInfo> = Vec::new();
        let mut seen = HashSet::new();
        let mut from_sources: Option<HashMap<String, String>> = None;
        for (kind, flag) in RULE_KINDS {
            let (text, named) = self.print_with_files(&agent, &format!("--name {flag}"))?;
            let listed = if named {
                parse_rule_list(&text)
            } else {
                let files = from_sources.get_or_insert_with(|| self.files_from_sources());
                parse_rule_names(&text)
                    .into_iter()
                    .map(|n| {
                        let f = files.get(&n).cloned();
                        (n, f)
                    })
                    .collect()
            };
            for (name, file) in listed {
                if !seen.insert(name.clone()) {
                    continue;
                }
                let file = self.rule_file(&name, file);
                let line = file
                    .as_deref()
                    .and_then(|f| self.locate(f, &name))
                    .map(|s| s.start_line);
                out.push(RuleInfo {
                    firings: counts.get(&name).copied().unwrap_or(0),
                    role: role_of(&name, kind).to_owned(),
                    kind: kind.to_owned(),
                    name,
                    file,
                    line,
                });
            }
        }
        Ok(json!({ "rules": out }))
    }

    fn rule_detail(&self, req: &Request, name: &str) -> Outcome {
        let (thread_id, agent) = self.agent_arg(req)?;
        let (kernel_file, text) = self.print_rule_with_file(&agent, name)?;
        let file = self.rule_file(name, kernel_file);
        let span = file.as_deref().and_then(|f| self.locate(f, name));
        let source = match (&file, span) {
            (Some(f), Some(s)) => std::fs::read_to_string(f)
                .ok()
                .and_then(|t| t.get(s.start..s.end).map(str::to_owned)),
            _ => None,
        };
        let firings = parse_firing_counts(&self.checked(&agent, &format!("firing-counts {name}"))?)
            .get(name)
            .copied()
            .unwrap_or(0);
        let matches = parse_matches(&self.checked(&agent, &format!("matches --wmes {name}"))?);
        let breaks = self.checked(&agent, "production break").unwrap_or_default();
        let breakpoint = breaks.split_whitespace().any(|w| w == name);
        let history: Vec<Value> = {
            let mut state = self.shared.state.lock().unwrap();
            let thread = state.thread(thread_id).ok_or("the agent is gone")?;
            let mut h = Vec::new();
            for i in (0..thread.trace.len()).rev() {
                let Some(r) = thread.trace.get(i) else {
                    continue;
                };
                if r.kind == TraceKind::Firing && r.rule.as_deref() == Some(name) {
                    h.push(json!({ "decision": r.decision, "index": r.index, "depth": r.depth }));
                    if h.len() == MAX_HISTORY {
                        break;
                    }
                }
            }
            h.reverse();
            // The recorded history has every firing, whatever the watch
            // level showed; the trace has only the lines it kept.
            let recorded = thread.history.rule_firings(name);
            let recorded_total: usize = recorded.iter().map(|f| f.1 as usize).sum();
            if recorded_total > h.len() {
                let mut all = Vec::new();
                'rule: for &(decision, count, index) in recorded.iter().rev() {
                    for _ in 0..count {
                        all.push(json!({ "decision": decision, "index": index, "depth": 0 }));
                        if all.len() == MAX_HISTORY {
                            break 'rule;
                        }
                    }
                }
                all.reverse();
                h = all;
            }
            h
        };
        Ok(json!({
            "name": name,
            "text": text.trim_end(),
            "file": file,
            "line": span.map(|s| s.start_line),
            "endLine": span.map(|s| s.end_line),
            "source": source,
            "firings": firings,
            "matches": matches,
            "history": history,
            "breakpoint": breakpoint,
        }))
    }

    fn why_not(&self, req: &Request) -> Outcome {
        let (thread_id, agent) = self.agent_arg(req)?;
        let text = req
            .arguments
            .get("pattern")
            .and_then(Value::as_str)
            .ok_or("soar/whyNot needs a pattern")?;
        let pattern = parse_pattern(text)
            .ok_or_else(|| format!("not a WME pattern: {text} (write it as (id ^attr value))"))?;
        let in_memory: Vec<Value> = {
            let mut state = self.shared.state.lock().unwrap();
            state
                .thread(thread_id)
                .and_then(|t| t.snapshot.as_ref())
                .map(|s| {
                    s.wmes
                        .iter()
                        .filter(|w| {
                            pattern.id.as_ref().is_none_or(|v| *v == w.id)
                                && pattern.attr.as_ref().is_none_or(|v| *v == w.attr)
                                && pattern.value.as_ref().is_none_or(|v| *v == w.value)
                        })
                        .map(|w| json!(w))
                        .collect()
                })
                .unwrap_or_default()
        };
        let all = split_rules(&self.checked(&agent, "print --full --all")?);
        let found = rules::creators(&all, &pattern);
        let more = found.len().saturating_sub(MAX_WHY_NOT);
        let mut candidates = Vec::new();
        for (rule, action, exact) in found.into_iter().take(MAX_WHY_NOT) {
            let m = parse_matches(&self.checked(&agent, &format!("matches {rule}"))?);
            candidates.push(rules::WhyNotCandidate {
                action: format!("({} ^{} {})", action.id, action.attr, action.value),
                exact,
                matched: m.matched,
                total: m.total,
                complete: m.complete,
                failing: m.failing().map(|c| c.text.clone()),
                rule,
            });
        }
        Ok(json!({
            "pattern": text,
            "inMemory": in_memory,
            "candidates": candidates,
            "more": more,
        }))
    }

    fn rule_edit(&self, req: &Request) -> Outcome {
        let (_, agent) = self.agent_arg(req)?;
        let args = &req.arguments;
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or("soar/ruleEdit needs the rule's text")?;
        let name = rule_name_of(text).ok_or("the text must be one rule: sp {name ...}")?;
        let write = args
            .get("writeToFile")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // The file must be known before `sp`: the kernel forgets it then.
        let file = if write {
            let kernel_file = self
                .print_rule_with_file(&agent, &name)
                .ok()
                .and_then(|(file, _)| file);
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| self.rule_file(&name, kernel_file))
                .ok_or_else(|| format!("{name} has no source file to write to"))?;
            Some(file)
        } else {
            None
        };
        let out = self
            .run_command(&agent, text, true)
            .map_err(|e| e.to_string())?;
        if out.is_error
            || out.text.contains("Production addition failed")
            || out.text.contains("(Ignoring production")
        {
            return Err(out.text.trim().to_owned());
        }
        let mut written = None;
        if let Some(file) = file {
            let source = std::fs::read_to_string(&file)
                .map_err(|e| format!("could not read {file}: {e}"))?;
            let updated = replace_rule(&source, &name, text).ok_or_else(|| {
                format!("{name} was entered, but it is not in {file}; the file is unchanged")
            })?;
            std::fs::write(&file, updated).map_err(|e| format!("could not write {file}: {e}"))?;
            self.shared
                .state
                .lock()
                .unwrap()
                .rule_files
                .insert(name.clone(), file.clone());
            written = Some(file);
        }
        Ok(json!({ "name": name, "output": out.text.trim(), "written": written }))
    }

    fn open_in_editor(&self, req: &Request) -> Outcome {
        let args = &req.arguments;
        let name = args.get("name").and_then(Value::as_str);
        let mut file = args.get("file").and_then(Value::as_str).map(str::to_owned);
        if file.is_none()
            && let Some(name) = name
        {
            file = self.rule_file(name, None);
        }
        let file = file.ok_or("the rule has no known source file")?;
        let line = args
            .get("line")
            .and_then(Value::as_u64)
            .or_else(|| {
                name.and_then(|n| self.locate(&file, n))
                    .map(|s| u64::from(s.start_line))
            })
            .unwrap_or(1);
        let project = find_visual_soar_project(Path::new(&file));
        let program = args
            .get("visualSoar")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let project_str = project.as_ref().map(|p| p.to_string_lossy().into_owned());
        match program {
            Some(program) => {
                launch_visual_soar(program, project_str.as_deref(), &file, line)?;
                Ok(
                    json!({ "opened": "visualSoar", "project": project_str, "file": file, "line": line }),
                )
            }
            None => {
                super::open_with_system(&file)?;
                Ok(
                    json!({ "opened": "system", "project": project_str, "file": file, "line": line }),
                )
            }
        }
    }
}

/// The Visual Soar project (`.vsa.json`, or the older `.vsa`) in the
/// file's folder or the nearest folder above it.
fn find_visual_soar_project(file: &Path) -> Option<PathBuf> {
    for dir in file.ancestors().skip(1).take(6) {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let n = p.to_string_lossy();
                n.ends_with(".vsa.json") || n.ends_with(".vsa")
            })
            .collect();
        found.sort_by_key(|p| !p.to_string_lossy().ends_with(".vsa.json"));
        if let Some(p) = found.into_iter().next() {
            return Some(p);
        }
    }
    None
}

/// Starts Visual Soar. `program` is its launcher (`VisualSoar.sh`, `.bat`
/// or `.jar`), or a command line with `{project}`, `{file}` and `{line}`
/// placeholders for a Visual Soar that can open a file at a line.
fn launch_visual_soar(
    program: &str,
    project: Option<&str>,
    file: &str,
    line: u64,
) -> Result<(), String> {
    let line = line.to_string();
    let (exe, args): (String, Vec<String>) = if program.contains('{') {
        let mut words = program.split_whitespace().map(|w| {
            w.replace("{project}", project.unwrap_or(""))
                .replace("{file}", file)
                .replace("{line}", &line)
        });
        let exe = words.next().ok_or("the Visual Soar command is empty")?;
        (exe, words.filter(|w| !w.is_empty()).collect())
    } else {
        let target = project.unwrap_or(file).to_owned();
        if program.ends_with(".jar") {
            (
                "java".to_owned(),
                vec!["-jar".to_owned(), program.to_owned(), target],
            )
        } else {
            (program.to_owned(), vec![target])
        }
    };
    std::process::Command::new(&exe)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start Visual Soar ({exe}): {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_nearest_project() {
        let dir = std::env::temp_dir().join(format!("vsa-test-{}", std::process::id()));
        let sub = dir.join("agent").join("elaborations");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("agent.vsa"), "").unwrap();
        std::fs::write(dir.join("agent.vsa.json"), "{}").unwrap();
        let file = sub.join("top-state.soar");
        assert_eq!(
            find_visual_soar_project(&file),
            Some(dir.join("agent.vsa.json"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
