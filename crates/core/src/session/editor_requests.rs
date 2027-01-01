//! Working with Visual Soar, by what every Visual Soar can already do.
//!
//! From the debugger: `soar/openInEditor` `{name?, file?, line?,
//! visualSoar?}` starts `visualSoar` (the program chosen in Settings) on the
//! rule's project. Visual Soar takes only a project, and a running one takes
//! no requests, so the answer says where the rule is for the user to find.
//! `opened` in it is `visualSoar` (started), `alreadyOpen` (it seems to be
//! open; asking again within a minute starts it anyway) or `system` (no
//! Visual Soar: the file is in the system editor).
//!
//! From Visual Soar: its Soar Runtime menu connects it to the kernel on port
//! 12121, and its rule editor's Runtime menu then sends the agent commands
//! (`sp`, `matches`, `excise`, `source`). The kernel tells the debugger of
//! each ([`crate::adapter::KernelEvent::CommandFromOther`]), which follows
//! along and sends the client a `soar/fromVisualSoar` event `{threadId,
//! name?, action, message}`. The action is `loaded` (a rule), `matches`
//! (the rule's matches are to be shown), `changed` (anything else that may
//! have changed the agent) or `refused`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Outcome, Session, sourced_file};
use crate::protocol::Request;
use crate::rules::rule_name_of;

/// The name Visual Soar gives its connection to a kernel.
const VISUAL_SOAR: &str = "visual-soar";

/// Commands of other programs that the debugger keeps up with. Soar echoes a
/// command's result just as it echoes the command, so anything else may be
/// output and is left alone.
const FOLLOWED: [&str; 20] = [
    "sp",
    "gp",
    "source",
    "load",
    "excise",
    "production",
    "init-soar",
    "init",
    "soar",
    "add-wme",
    "remove-wme",
    "wm",
    "decide",
    "srand",
    "learn",
    "chunk",
    "rl",
    "smem",
    "epmem",
    "svs",
];

/// How long "it is open already" stands before it is said again.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// What the debugger knows of the Visual Soars it started.
#[derive(Default)]
pub(super) struct Editors {
    /// The projects it started one on.
    started: Vec<PathBuf>,
    /// The project last said to be open already, and when.
    told: Option<(PathBuf, Instant)>,
}

impl Editors {
    /// Whether to say that `project` is open already rather than start a
    /// Visual Soar on it. A launcher ends at once, so the debugger cannot
    /// see whether the one it started was closed since; hence a second
    /// request soon after the first is taken as "it is not open".
    fn seems_open(&mut self, project: &Path, connected: bool) -> bool {
        let told = self.told.take();
        let insists = told.is_some_and(|(p, at)| p == project && at.elapsed() < ASK_AGAIN);
        if insists || !(connected || self.started.iter().any(|p| p == project)) {
            return false;
        }
        self.told = Some((project.to_owned(), Instant::now()));
        true
    }

    fn started(&mut self, project: &Path) {
        if !self.started.iter().any(|p| p == project) {
            self.started.push(project.to_owned());
        }
    }
}

impl Session {
    /// Whether a Visual Soar is connected to the kernel.
    fn visual_soar_connected(&self) -> bool {
        self.adapter()
            .is_ok_and(|a| a.clients().iter().any(|c| c == VISUAL_SOAR))
    }

    /// Follows a command that another program gave an agent: `command` is
    /// running, or has just run.
    pub(super) fn command_from_other(&self, agent: &str, command: &str) {
        let command = command.trim();
        let words: Vec<&str> = command.split_whitespace().collect();
        let matches = matches!(words[..], ["matches", _]);
        if !matches && !words.first().is_some_and(|w| FOLLOWED.contains(w)) {
            return;
        }
        let id = self.shared.state.lock().unwrap().thread_by_name(agent).id;
        if !self.visual_soar_connected() {
            self.follow(agent, command);
            return;
        }
        let running = || {
            let running = self.shared.state.lock().unwrap().running;
            running.then(|| format!("{agent} is running. Stop it to see what Visual Soar sent."))
        };
        let (name, action, message) = if let Some(name) = rule_name_of(command) {
            let (action, message) = match running()
                .map_or_else(|| self.load_from_editor(id, agent, &name, command), Err)
            {
                Ok(message) => ("loaded", message),
                Err(message) => ("refused", message),
            };
            (Some(name), action, message)
        } else if let ["matches", name] = words[..] {
            let (action, message) = match running().map_or_else(|| self.has_rule(agent, name), Err)
            {
                Ok(()) => (
                    "matches",
                    format!("Showing the matches of {name} in {agent}, as asked in Visual Soar."),
                ),
                Err(message) => ("refused", message),
            };
            (Some(name.to_owned()), action, message)
        } else {
            self.follow(agent, command);
            let message = format!("From Visual Soar, in {agent}: {command}");
            (None, "changed", message)
        };
        self.shared.send_event(
            "soar/fromVisualSoar",
            json!({ "threadId": id, "name": name, "action": action, "message": message }),
        );
    }

    /// Keeps up with a command the debugger did not run.
    fn follow(&self, agent: &str, command: &str) {
        let file = command
            .starts_with("source")
            .then(|| sourced_file(command))
            .flatten();
        if let Some(file) = &file
            && cfg!(windows)
            && command.contains('\\')
        {
            // Visual Soar quotes the path as Windows writes it, and Soar
            // drops the backslashes and finds no such file.
            let path = file.to_string_lossy().replace('\\', "/");
            let _ = self.run_command(agent, &format!("source {{{path}}}"), true);
            return;
        }
        if let Ok(adapter) = self.adapter() {
            self.journal(agent, command, &*adapter);
        }
        if file.is_some() {
            self.note_sourced(agent, command);
        }
        self.note_changes(agent, command);
    }

    /// Enters a rule that Visual Soar has just sent once more, which leaves
    /// the agent as it is and tells whether Soar took the rule; the kernel
    /// tells only the program that sent it.
    fn load_from_editor(
        &self,
        thread_id: i64,
        agent: &str,
        name: &str,
        rule: &str,
    ) -> Result<String, String> {
        let request = Request {
            seq: 0,
            command: "soar/ruleEdit".into(),
            arguments: json!({ "threadId": thread_id, "text": rule }),
        };
        let entered = self
            .rule_edit(&request)
            .map_err(|e| format!("{agent} did not take {name} from Visual Soar: {e}"))?;
        // Soar ignores a rule that another one says already.
        let output = entered["output"].as_str().unwrap_or("");
        let twin = output
            .split_once(&format!("Ignoring {name} because it is a duplicate of "))
            .and_then(|(_, rest)| rest.split_whitespace().next());
        match twin {
            Some(twin) if twin != name => Err(format!(
                "{agent} did not take {name} from Visual Soar: it is the same as its rule {twin}."
            )),
            _ => Ok(format!("Visual Soar loaded {name} in {agent}.")),
        }
    }

    fn has_rule(&self, agent: &str, name: &str) -> Result<(), String> {
        self.print_with_files(agent, name)
            .is_ok_and(|(text, _)| text.contains("sp {"))
            .then_some(())
            .ok_or_else(|| {
                format!(
                    "{agent} has no rule {name}. Send it from Visual Soar first, then try again."
                )
            })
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
        let project = find_visual_soar_project(Path::new(&file)).map(|p| absolute(&p));
        let program = args
            .get("visualSoar")
            .and_then(Value::as_str)
            // Windows' "Copy as path" puts quotes around it.
            .map(|p| p.trim().trim_matches('"'))
            .filter(|s| !s.is_empty());
        let at_line = program.is_some_and(|p| p.contains("{line}"));
        let connected = self.visual_soar_connected();
        let seems_open = !at_line
            && project.as_deref().is_some_and(|p| {
                let mut state = self.shared.state.lock().unwrap();
                state.editors.seems_open(p, connected)
            });
        let opened = if seems_open {
            "alreadyOpen"
        } else if let Some(program) = program {
            let shown = project.as_ref().map(|p| p.to_string_lossy());
            let full_path = absolute(Path::new(&file));
            launch_visual_soar(
                program,
                shown.as_deref(),
                &full_path.to_string_lossy(),
                line,
            )?;
            if let Some(project) = &project {
                self.shared.state.lock().unwrap().editors.started(project);
            }
            "visualSoar"
        } else {
            super::open_with_system(&file)?;
            "system"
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
    use crate::adapter::{FakeKernel, KernelAdapter};
    use crate::protocol::Message;

    const RULE: &str = "sp {fake*apply*wait\n  (state <s>)\n-->\n  (<s> ^waited yes)\n}";

    /// What Visual Soar sent, as (action, rule, message).
    type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

    fn session(kernel: Arc<dyn KernelAdapter>) -> (Session, Seen) {
        let seen = Seen::default();
        let sink = seen.clone();
        let session = Session::with_adapter(
            kernel,
            Arc::new(move |m| {
                if let Message::Event(e) = m
                    && e.event == "soar/fromVisualSoar"
                {
                    let text = |key: &str| e.body[key].as_str().unwrap_or("").to_owned();
                    let entry = (text("action"), text("name"), text("message"));
                    sink.lock().unwrap().push(entry);
                }
            }),
        )
        .unwrap();
        (session, seen)
    }

    fn ask(session: &Session, command: &str, arguments: Value) -> Value {
        let request = Request {
            seq: 1,
            command: command.into(),
            arguments,
        };
        session.rule_request(&request).unwrap().unwrap()
    }

    #[test]
    fn follows_what_visual_soar_sends() {
        let kernel = Arc::new(FakeKernel::new());
        kernel.add_client(VISUAL_SOAR);
        let (session, seen) = session(kernel);
        let last = || seen.lock().unwrap().last().cloned().unwrap();
        let dir = std::env::temp_dir().join(format!("from-vs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wait.soar");
        std::fs::write(&file, format!("# top\n{RULE}\n")).unwrap();
        let entered = |session: &Session| {
            ask(session, "soar/rule", json!({ "name": "fake*apply*wait" }))["entered"].clone()
        };

        session.command_from_other("soar1", &format!("source \"{}\"", file.display()));
        assert_eq!(last().0, "changed");
        assert_eq!(entered(&session), Value::Null);

        let edited = RULE.replace("yes", "no");
        session.command_from_other("soar1", &edited);
        let (action, name, message) = last();
        assert_eq!((&*action, &*name), ("loaded", "fake*apply*wait"));
        assert_eq!(message, "Visual Soar loaded fake*apply*wait in soar1.");

        session.command_from_other("soar1", "matches fake*apply*wait");
        assert_eq!(last().0, "matches");
        session.command_from_other("soar1", "matches no*such*rule");
        assert_eq!(last().0, "refused");
        assert!(last().2.contains("has no rule no*such*rule"));

        session.shared.state.lock().unwrap().running = true;
        session.command_from_other("soar1", RULE);
        assert_eq!(last().0, "refused");
        assert!(last().2.contains("soar1 is running"));

        let count = seen.lock().unwrap().len();
        session.command_from_other("soar1", "print s1");
        // A result, as Soar echoes it.
        session.command_from_other("soar1", "#*\nTotal: 5 productions sourced.");
        assert_eq!(seen.lock().unwrap().len(), count);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_programs_do_not_move_the_debugger() {
        let (session, seen) = session(Arc::new(FakeKernel::new()));
        session.command_from_other("soar1", "matches fake*apply*wait");
        session.command_from_other("soar1", "excise fake*apply*wait");
        assert!(seen.lock().unwrap().is_empty());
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
            session.load_from_editor(1, "soar", name, &format!("sp {{{name} {body}}}"))
        };
        let body = "(state <s> ^superstate nil) --> (<s> ^a 1)";
        assert!(load("first", body).is_ok());
        assert!(load("first", body).is_ok());
        let twin = load("second", body).unwrap_err();
        assert!(twin.contains("the same as its rule first"), "{twin}");
        assert!(load("third", "(state <s> --> )").is_err());
        assert!(session.has_rule("soar", "first").is_ok());
        assert!(session.has_rule("soar", "third").is_err());
    }

    #[test]
    fn does_not_start_visual_soar_twice_unless_asked_again() {
        let (a, b) = (Path::new("/a.vsa.json"), Path::new("/b.vsa.json"));
        let mut editors = Editors::default();
        assert!(!editors.seems_open(a, false));
        editors.started(a);
        assert!(editors.seems_open(a, false));
        assert!(!editors.seems_open(a, false), "asked again");
        assert!(editors.seems_open(a, false));
        assert!(!editors.seems_open(b, false), "another project");
        assert!(editors.seems_open(b, true), "connected to the kernel");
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
