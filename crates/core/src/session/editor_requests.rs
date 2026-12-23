//! The link with Visual Soar, over [`tool_link`].
//!
//! From the debugger: `soar/openInEditor` `{name?, file?, line?,
//! visualSoar?}` opens a rule in Visual Soar at its line. A running Visual
//! Soar is asked first; if none has the rule's project, `visualSoar` (the
//! program chosen in Settings) is started on it. Without a Visual Soar the
//! file opens in the system editor.
//!
//! From Visual Soar, about the agent being shown:
//!
//! | Request | Does |
//! | --- | --- |
//! | `hello` `{file}` | `{agent, hasFile}`: the agent, and whether it has rules of the file |
//! | `loadRule` `{name, text, file}` | enters the rule, with the text the editor has |
//! | `showMatches` `{name, file}` | shows the rule and its matches |
//!
//! The last two answer with a `message` for the user, and send the client a
//! `soar/ruleFromEditor` event `{threadId, name, action, message}` with the
//! action `loaded` or `matches`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::protocol::Request;
use crate::rules::parse_rule_list;
use crate::tool_link::{self, Listener, Peer, same_file};

/// How long Visual Soar may take to start, a slow computer included.
const EDITOR_START: Duration = Duration::from_secs(30);

impl Session {
    /// Lets Visual Soar find this session. The link lasts as long as the
    /// listener is kept.
    pub fn listen_for_editors(&self) -> std::io::Result<Listener> {
        let session = self.clone();
        tool_link::listen(&self.link_dir()?, tool_link::DEBUGGER, move |request| {
            session.editor_request(request)
        })
    }

    fn link_dir(&self) -> std::io::Result<PathBuf> {
        let dir = self.shared.state.lock().unwrap().link_dir.clone();
        dir.or_else(tool_link::default_dir)
            .ok_or_else(|| std::io::Error::other("there is no home folder"))
    }

    fn editor_request(&self, request: &Value) -> Outcome {
        let text = |key: &str| request.get(key).and_then(Value::as_str);
        let name = || text("name").ok_or("the request names no rule");
        match text("command").unwrap_or("") {
            "hello" => {
                let agent = self.shown_agent();
                let has_file = match (&agent, text("file")) {
                    (Some((_, agent)), Some(file)) => self.has_rules_of(agent, Path::new(file)),
                    _ => false,
                };
                Ok(json!({ "agent": agent.map(|a| a.1), "hasFile": has_file }))
            }
            "loadRule" => {
                let rule = text("text").ok_or("the request has no rule")?;
                self.load_from_editor(name()?, rule, text("file"))
            }
            "showMatches" => self.show_from_editor(name()?),
            other => Err(format!(
                "The Soar Debugger does not know the request \"{other}\"."
            )),
        }
    }

    /// The agent the client shows, or else the first one.
    fn shown_agent(&self) -> Option<(i64, String)> {
        let state = self.shared.state.lock().unwrap();
        state.adapter.as_ref()?;
        let shown = state
            .threads
            .iter()
            .find(|t| Some(t.id) == state.shown)
            .or(state.threads.first())?;
        Some((shown.id, shown.name.clone()))
    }

    /// The agent shown, if commands can be sent to it now.
    fn idle_agent(&self) -> Result<(i64, String), String> {
        let (id, agent) = self.shown_agent().ok_or(
            "The Soar Debugger has no agent. Start or attach to a kernel there, then try again.",
        )?;
        if self.shared.state.lock().unwrap().running {
            return Err(format!(
                "{agent} is running. Stop it in the Soar Debugger, then try again."
            ));
        }
        Ok((id, agent))
    }

    fn has_rules_of(&self, agent: &str, file: &Path) -> bool {
        let running = {
            let state = self.shared.state.lock().unwrap();
            if state
                .rule_files
                .values()
                .any(|f| same_file(Path::new(f), file))
            {
                return true;
            }
            state.running
        };
        if running {
            return false;
        }
        // Many rules share a file.
        let files: HashSet<String> = match self.print_with_files(agent, "--name --user") {
            Ok((text, true)) => parse_rule_list(&text)
                .into_iter()
                .filter_map(|(_, f)| f)
                .collect(),
            _ => self.files_from_sources().into_values().collect(),
        };
        files.iter().any(|f| same_file(Path::new(f), file))
    }

    fn load_from_editor(&self, name: &str, rule: &str, file: Option<&str>) -> Outcome {
        let (thread_id, agent) = self.idle_agent()?;
        let request = Request {
            seq: 0,
            command: "soar/ruleEdit".into(),
            arguments: json!({ "threadId": thread_id, "text": rule }),
        };
        let entered = self.rule_edit(&request)?;
        // Soar ignores a rule that another one says already.
        let output = entered["output"].as_str().unwrap_or("");
        let twin = output
            .split_once(&format!("Ignoring {name} because it is a duplicate of "))
            .and_then(|(_, rest)| rest.split_whitespace().next());
        if let Some(twin) = twin
            && twin != name
        {
            return Err(format!(
                "{agent} did not take {name}: it is the same as its rule {twin}."
            ));
        }
        let message = format!("Loaded {name} in {agent}.");
        if let Some(file) = file {
            // Soar knows no file for a rule that was not sourced.
            self.shared
                .state
                .lock()
                .unwrap()
                .rule_files
                .insert(name.to_owned(), file.to_owned());
        }
        self.tell_client(thread_id, name, "loaded", &message);
        Ok(json!({ "message": message }))
    }

    fn show_from_editor(&self, name: &str) -> Outcome {
        let (thread_id, agent) = self.idle_agent()?;
        let has_rule = self
            .print_with_files(&agent, name)
            .is_ok_and(|(text, _)| text.contains("sp {"));
        if !has_rule {
            return Err(format!(
                "{agent} has no rule {name}. Load it first, then try again."
            ));
        }
        let message = format!("Showing the matches of {name} in {agent}.");
        self.tell_client(thread_id, name, "matches", &message);
        Ok(json!({ "message": message }))
    }

    fn tell_client(&self, thread_id: i64, name: &str, action: &str, message: &str) {
        self.shared.send_event(
            "soar/ruleFromEditor",
            json!({ "threadId": thread_id, "name": name, "action": action, "message": message }),
        );
    }

    pub(super) fn open_in_editor(&self, req: &Request) -> Outcome {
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
        let project = find_visual_soar_project(Path::new(&file))
            .map(|p| absolute(&p).to_string_lossy().into_owned());
        let program = args
            .get("visualSoar")
            .and_then(Value::as_str)
            // Windows' "Copy as path" puts quotes around it.
            .map(|p| p.trim().trim_matches('"'))
            .filter(|s| !s.is_empty());
        let link_dir = self.link_dir().map_err(|e| e.to_string())?;
        let full_path = absolute(Path::new(&file));
        let rule = OpenRule {
            link_dir: &link_dir,
            file: &full_path.to_string_lossy(),
            line,
            name: name.unwrap_or(""),
            project: project.as_deref(),
        };
        let (opened, at_line) = if rule.open_in_running(program.is_some())? {
            ("visualSoar", true)
        } else if let Some(program) = program {
            ("visualSoar", rule.start(program)?)
        } else {
            super::open_with_system(&file)?;
            ("system", false)
        };
        Ok(json!({
            "opened": opened,
            "atLine": at_line,
            "project": project,
            "file": file,
            "line": line,
        }))
    }
}

/// A rule to open in Visual Soar.
struct OpenRule<'a> {
    link_dir: &'a Path,
    file: &'a str,
    line: u64,
    name: &'a str,
    project: Option<&'a str>,
}

impl OpenRule<'_> {
    /// Opens the rule in a Visual Soar that is running: the one that has the
    /// file in its project, or one with no project open. One with another
    /// project gets the file by itself, but only if `can_start` is false or
    /// the file has no project to start another Visual Soar on.
    fn open_in_running(&self, can_start: bool) -> Result<bool, String> {
        let mut free = None;
        let mut other = None;
        for peer in tool_link::peers(self.link_dir, tool_link::VISUAL_SOAR) {
            let Ok(hello) = self.hello(&peer) else {
                continue;
            };
            if hello["hasFile"] == true {
                return self.open_in(&peer);
            }
            let slot = if hello["project"].is_null() {
                &mut free
            } else {
                &mut other
            };
            slot.get_or_insert(peer);
        }
        if can_start && self.project.is_some() {
            other = None;
        }
        match free.or(other) {
            Some(peer) => self.open_in(&peer),
            None => Ok(false),
        }
    }

    fn hello(&self, peer: &Peer) -> Result<Value, String> {
        peer.request("hello", json!({ "file": self.file }))
    }

    fn open_in(&self, peer: &Peer) -> Result<bool, String> {
        peer.request(
            "open",
            json!({
                "file": self.file,
                "line": self.line,
                "rule": self.name,
                "project": self.project,
            }),
        )
        .map(|_| true)
        .map_err(|e| format!("Visual Soar could not open the rule: {e}"))
    }

    /// Starts Visual Soar and opens the rule in it once it answers. Returns
    /// whether it did; a Visual Soar without the link only opens the project.
    fn start(&self, program: &str) -> Result<bool, String> {
        let peers = || tool_link::peers(self.link_dir, tool_link::VISUAL_SOAR);
        let before: Vec<u32> = peers().iter().map(Peer::pid).collect();
        launch_visual_soar(program, self.project, self.file, self.line)?;
        if program.contains("{line}") {
            return Ok(true);
        }
        let deadline = Instant::now() + EDITOR_START;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            for peer in peers() {
                // It appears in the link folder once its project is open.
                if !before.contains(&peer.pid()) && self.hello(&peer).is_ok() {
                    return self.open_in(&peer);
                }
            }
        }
        Ok(false)
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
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
/// placeholders.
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
        // It takes a project, not a rule file.
        let project = project.map(str::to_owned);
        if program.to_lowercase().ends_with(".jar") {
            let mut args = vec!["-jar".to_owned(), program.to_owned()];
            args.extend(project);
            ("java".to_owned(), args)
        } else {
            (program.to_owned(), project.into_iter().collect())
        }
    };
    let mut command = std::process::Command::new(&exe);
    command.args(&args);
    // VisualSoar.bat looks for `bin\VisualSoar.jar` in the current folder.
    if let Some(folder) = Path::new(&exe).parent()
        && folder.is_absolute()
    {
        command.current_dir(folder);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start Visual Soar ({exe}): {e}"))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::adapter::FakeKernel;
    use crate::protocol::Message;

    const RULE: &str = "sp {fake*apply*wait\n  (state <s>)\n-->\n  (<s> ^waited yes)\n}";

    fn session(dir: &Path) -> (Session, Arc<Mutex<Vec<Message>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let session = Session::with_adapter(
            Arc::new(FakeKernel::new()),
            Arc::new(move |m| sink.lock().unwrap().push(m)),
        )
        .unwrap();
        session.shared.state.lock().unwrap().link_dir = Some(dir.to_owned());
        (session, events)
    }

    fn open_request(file: &Path) -> Request {
        Request {
            seq: 1,
            command: "soar/openInEditor".into(),
            arguments: json!({ "name": "a*rule", "file": file, "line": 7 }),
        }
    }

    /// The `soar/ruleFromEditor` events so far, as (action, rule).
    fn from_editor(events: &Mutex<Vec<Message>>) -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|m| match m {
                Message::Event(e) if e.event == "soar/ruleFromEditor" => {
                    Some((text(&e.body["action"]), text(&e.body["name"])))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn visual_soar_loads_and_shows_rules() {
        let dir = tool_link::test_dir("from-editor");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wait.soar");
        std::fs::write(&file, format!("# top\n{RULE}\n")).unwrap();
        let (session, events) = session(&dir);
        let listener = session.listen_for_editors().unwrap();
        let debugger = tool_link::peers(&dir, tool_link::DEBUGGER).remove(0);

        let hello = json!({ "file": file });
        let reply = debugger.request("hello", hello.clone()).unwrap();
        assert_eq!(reply["agent"], "soar1");
        assert_eq!(reply["hasFile"], false);
        let load = json!({ "name": "fake*apply*wait", "text": RULE, "file": file });
        let reply = debugger.request("loadRule", load.clone()).unwrap();
        assert_eq!(reply["message"], "Loaded fake*apply*wait in soar1.");
        // The rule's file is known now, and whether it says something else.
        let detail = |session: &Session| {
            let request = Request {
                seq: 2,
                command: "soar/rule".into(),
                arguments: json!({ "name": "fake*apply*wait" }),
            };
            session.rule_request(&request).unwrap().unwrap()
        };
        assert_eq!(detail(&session)["entered"], Value::Null);
        let edited = RULE.replace("yes", "no");
        let load_edited = json!({ "name": "fake*apply*wait", "text": edited, "file": file });
        debugger.request("loadRule", load_edited).unwrap();
        assert_eq!(detail(&session)["entered"], json!(edited));
        assert_eq!(detail(&session)["source"], RULE);
        assert_eq!(debugger.request("hello", hello).unwrap()["hasFile"], true);

        let show = json!({ "name": "fake*apply*wait", "file": file });
        debugger.request("showMatches", show).unwrap();
        let missing = debugger.request("showMatches", json!({ "name": "no*such*rule" }));
        assert!(missing.unwrap_err().contains("has no rule no*such*rule"));
        let expected =
            ["loaded", "loaded", "matches"].map(|a| (a.to_owned(), "fake*apply*wait".to_owned()));
        assert_eq!(from_editor(&events), expected);

        session.shared.state.lock().unwrap().running = true;
        let running = debugger.request("loadRule", load).unwrap_err();
        assert!(running.contains("soar1 is running"), "{running}");
        drop(listener);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A real kernel's words for a rule it does not take.
    #[cfg(feature = "soar-rust")]
    #[test]
    fn rules_a_kernel_ignores_are_not_loaded() {
        let session = Session::new(Arc::new(|_| {}));
        let launch = Request {
            seq: 1,
            command: "launch".into(),
            arguments: json!({ "kernel": "soar-rust" }),
        };
        session.handle(Message::Request(launch));
        let load = |name: &str, body: &str| {
            session.load_from_editor(name, &format!("sp {{{name} {body}}}"), None)
        };
        let body = "(state <s> ^superstate nil) --> (<s> ^a 1)";
        assert!(load("first", body).is_ok());
        assert!(load("first", body).is_ok());
        let twin = load("second", body).unwrap_err();
        assert!(twin.contains("the same as its rule first"), "{twin}");
        assert!(load("third", "(state <s> --> )").is_err());
        assert!(session.show_from_editor("first").is_ok());
        assert!(session.show_from_editor("third").is_err());
    }

    #[test]
    fn opens_a_rule_in_the_visual_soar_that_has_its_file() {
        let dir = tool_link::test_dir("to-editor");
        let (session, _) = session(&dir);
        let file = dir.join("elaborate.soar");
        let asked = Arc::new(Mutex::new(Vec::new()));
        // Two of them, in folders of their own since they share a process.
        let editor = |folder: &str, has_file: bool| {
            let asked = asked.clone();
            let folder = dir.join(folder);
            let listener = tool_link::listen(&folder, tool_link::VISUAL_SOAR, move |r| {
                if r["command"] == "open" {
                    asked.lock().unwrap().push((has_file, r.clone()));
                }
                Ok(json!({ "project": "/some/project.vsa.json", "hasFile": has_file }))
            });
            let name = format!("{}-{}.json", tool_link::VISUAL_SOAR, std::process::id());
            std::fs::rename(folder.join(name), dir.join(format!("{has_file}.json"))).unwrap();
            listener.unwrap()
        };
        let _with = editor("a", true);
        let _without = editor("b", false);

        let opened = session.open_in_editor(&open_request(&file)).unwrap();
        assert_eq!(opened["opened"], "visualSoar");
        assert_eq!(opened["atLine"], true);
        {
            let asked = asked.lock().unwrap();
            assert_eq!(asked.len(), 1);
            assert!(asked[0].0);
            assert_eq!(asked[0].1["line"], 7);
            assert_eq!(asked[0].1["rule"], "a*rule");
            assert_eq!(asked[0].1["file"], json!(file));
        }

        // Only one with another project left: it gets the file anyway.
        std::fs::remove_file(dir.join("true.json")).unwrap();
        session.open_in_editor(&open_request(&file)).unwrap();
        assert!(!asked.lock().unwrap()[1].0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
