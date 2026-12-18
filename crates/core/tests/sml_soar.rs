//! Integration test against a real Soar kernel over SML.
//!
//! Set `SOAR_BIN` to the `soar` command-line program of a Soar 9.6 build
//! (for example `out/soar` in a Soar checkout). Without it the test only
//! prints that it was skipped. CI builds Soar and sets it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use soar_debugger_core::protocol::{Message, Request};
use soar_debugger_core::session::Session;

struct Client {
    session: Session,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    seq: i64,
}

impl Client {
    fn new() -> Self {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let session = Session::new(Arc::new(move |m| {
            if let Message::Event(e) = m {
                sink.lock().unwrap().push((e.event, e.body));
            }
        }));
        Self {
            session,
            events,
            seq: 0,
        }
    }

    fn request(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
        self.seq += 1;
        let out = self.session.handle(Message::Request(Request {
            seq: self.seq,
            command: command.into(),
            arguments,
        }));
        match &out[0] {
            Message::Response(r) if r.success => Ok(r.body.clone()),
            Message::Response(r) => Err(r.message.clone().unwrap_or_default()),
            other => panic!("expected a response, got {other:?}"),
        }
    }

    fn ok(&mut self, command: &str, arguments: Value) -> Value {
        self.request(command, arguments)
            .unwrap_or_else(|e| panic!("{command} failed: {e}"))
    }

    fn wait_event(&self, name: &str, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut events = self.events.lock().unwrap();
                if let Some(i) = events.iter().position(|(n, _)| n == name) {
                    return events.remove(i).1;
                }
            }
            assert!(Instant::now() < deadline, "no {name} event");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rows(&mut self, view: Value) -> Vec<Value> {
        let t = self.ok(
            "soar/trace",
            json!({"view": view, "start": 0, "count": 5000}),
        );
        t["rows"].as_array().unwrap().clone()
    }
}

#[test]
fn soar_9_6_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/agents/water-jug-lookahead.soar"
    );

    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    let body = c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    let kernel = body["soar"]["kernel"].as_str().unwrap().to_owned();
    assert!(kernel.starts_with("Soar 9."), "kernel {kernel}");
    let threads = c.ok("threads", Value::Null);
    let agent = threads["threads"][0]["name"].as_str().unwrap().to_owned();
    assert_eq!(agent, "soar");

    // Sourcing was recorded with its output.
    let rows = c.rows(json!({}));
    assert_eq!(rows[0]["kind"], "command");
    assert!(rows[0]["text"].as_str().unwrap().starts_with("source "));

    // Commands, with output and errors.
    let out = c.ok("evaluate", json!({"expression": "print s1"}));
    assert!(
        out["result"].as_str().unwrap().contains("^superstate nil"),
        "{out}"
    );
    let out = c.ok(
        "evaluate",
        json!({"expression": "sp {broken (state <s> -->)}"}),
    );
    assert_eq!(out["soar"]["isError"], true, "{out}");

    // Step twelve decisions at watch 5: into the look-ahead search.
    c.ok("evaluate", json!({"expression": "watch 5"}));
    c.ok("soar/run", json!({"unit": "decision", "count": 12}));
    c.wait_event("continued", Duration::from_secs(10));
    let stopped = c.wait_event("stopped", Duration::from_secs(30));
    assert_eq!(stopped["soar"]["decisions"]["1"], 12, "{stopped}");
    // A run by decisions stops before the apply phase.
    assert_eq!(stopped["soar"]["phases"]["1"], "apply", "{stopped}");

    let decisions = c.rows(json!({"kinds": ["decision", "state"]}));
    let texts: Vec<&str> = decisions
        .iter()
        .map(|r| r["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts[0], "O: O1 (initialize-water-jug-look-ahead)");
    assert_eq!(texts[1], "==>S: S2 (operator tie)");
    assert_eq!(texts.len(), 12, "{texts:?}");
    assert_eq!(decisions[1]["depth"], 2);
    assert_eq!(decisions[11]["decision"], 12);

    // The full trace has firings, WME changes and preferences, nested.
    let all = c.rows(json!({}));
    for kind in ["phase", "firing", "wmeAdd", "preference", "output"] {
        assert!(all.iter().any(|r| r["kind"] == kind), "no {kind} line");
    }
    let firing = all.iter().find(|r| r["kind"] == "firing").unwrap();
    assert!(firing["rule"].is_string());

    // Folding substates hides the search under S2.
    let folded = c.rows(json!({"fold": {"substates": true}}));
    let s2 = folded
        .iter()
        .find(|r| r["text"] == "==>S: S2 (operator tie)")
        .unwrap();
    assert!(s2["hidden"].as_u64().unwrap() > 100, "{s2}");
    assert!(folded.len() < all.len() / 2);

    // Search by operator name finds the evaluate-operator decisions.
    let found = c.ok(
        "soar/traceSearch",
        json!({"query": "evaluate-operator", "by": "operator"}),
    );
    assert!(found["total"].as_u64().unwrap() >= 3, "{found}");
    assert!(!found["ancestors"].as_array().unwrap().is_empty());

    // Completion of rule names comes from the kernel.
    let comp = c.ok(
        "completions",
        json!({"text": "matches water-jug*app", "column": 22}),
    );
    let labels: Vec<&str> = comp["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"water-jug*apply*fill"), "{labels:?}");

    // One phase step runs the apply phase; output comes next.
    c.ok("stepIn", json!({}));
    let stopped = c.wait_event("stopped", Duration::from_secs(30));
    assert_eq!(stopped["soar"]["phases"]["1"], "output", "{stopped}");

    // Run without a limit, then stop it.
    c.ok("evaluate", json!({"expression": "watch 1"}));
    c.ok("continue", json!({}));
    c.wait_event("continued", Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(300));
    c.ok("pause", json!({}));
    let stopped = c.wait_event("stopped", Duration::from_secs(30));
    assert!(
        stopped["soar"]["decisions"]["1"].as_u64().unwrap() > 12,
        "{stopped}"
    );

    // A second agent becomes a second thread.
    let created = c.ok("soar/createAgent", json!({"name": "second"}));
    assert_eq!(created["threadId"], 2);
    let event = c.wait_event("thread", Duration::from_secs(10));
    assert_eq!(event["reason"], "started");
    let out = c.ok("evaluate", json!({"expression": "print s1", "threadId": 2}));
    assert!(out["result"].as_str().unwrap().contains("S1"));

    c.ok("disconnect", json!({"terminateDebuggee": true}));
}

/// How fast a traced run goes over SML: 200 decisions at watch 1, each a
/// trace event the kernel waits on. Prints the rate; fails only if it is far
/// too slow (which delayed acknowledgements cause, at about 25 a second).
#[test]
fn traced_run_speed() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/counter.soar");
    let mut c = Client::new();
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    c.ok("evaluate", json!({"expression": "watch 1"}));
    let start = Instant::now();
    c.ok("soar/run", json!({"unit": "decision", "count": 200}));
    let stopped = c.wait_event("stopped", Duration::from_secs(60));
    let elapsed = start.elapsed();
    assert_eq!(stopped["soar"]["decisions"]["1"], 200, "{stopped}");
    let rate = 200.0 / elapsed.as_secs_f64();
    eprintln!("200 traced decisions in {elapsed:?}: {rate:.0} a second");
    if cfg!(target_os = "linux") {
        assert!(
            rate > 60.0,
            "traced run too slow: {rate:.0} decisions a second"
        );
    }
    c.ok("disconnect", json!({}));
}

/// Stage 2 state views over SML: the goal stack, working memory with change
/// marks, operator preferences, WME support and DAP variables.
#[test]
fn state_views_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/agents/water-jug-lookahead.soar"
    );
    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    let first = c.ok("soar/state", json!({}));
    assert_eq!(first["decision"], 0);

    c.ok("soar/run", json!({"unit": "decision", "count": 5}));
    c.wait_event("stopped", Duration::from_secs(20));
    let s = c.ok("soar/state", json!({}));
    assert_eq!(s["decision"], 5);
    assert_eq!(s["since"], 0);
    let stack = s["stack"].as_array().unwrap();
    assert_eq!(stack.len(), 3, "{stack:?}");
    assert_eq!(stack[1]["impasse"], "operator tie");
    assert_eq!(stack[2]["impasse"], "operator no-change");
    assert!(stack[1]["startDecision"].as_u64().is_some(), "{stack:?}");
    let wmes = s["wmes"].as_array().unwrap();
    assert!(
        wmes.iter()
            .any(|w| w["id"] == "S3" && w["attr"] == "superstate" && w["value"] == "S2")
    );
    assert!(wmes.iter().any(|w| w["id"] == "S1" && w["attr"] == "jug"));
    assert!(!s["added"].as_array().unwrap().is_empty());

    let p = c.ok("soar/preferences", json!({"state": "S3"}));
    let candidates = p["candidates"].as_array().unwrap();
    assert!(candidates.len() >= 2, "{p}");
    assert!(
        candidates.iter().any(|c| c["preferences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["kind"] == "rejects" && p["rule"].as_str().is_some())),
        "{p}"
    );

    let support = c.ok("soar/wmeSupport", json!({"id": "S1"}));
    assert!(
        support["support"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["attr"] == "jug" && w["support"] == "O" && w["rule"].as_str().is_some()),
        "{support}"
    );

    let frames = c.ok("stackTrace", json!({}));
    assert_eq!(frames["totalFrames"], 3);
    let top = frames["stackFrames"][2]["id"].clone();
    let vars = c.ok("variables", json!({"variablesReference": top}));
    assert!(
        vars["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "^jug" && v["variablesReference"].as_i64().unwrap() > 0)
    );
    c.ok("disconnect", json!({"terminateDebuggee": true}));
}

#[test]
fn rules_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    // A copy of the agent, since the test writes an edited rule back.
    let dir = std::env::temp_dir().join(format!("rules-over-sml-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let agent_file = dir.join("water-jug.soar");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/agents/water-jug-lookahead.soar"
        ),
        &agent_file,
    )
    .unwrap();
    let path = agent_file.to_string_lossy().into_owned();

    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    c.ok("launch", json!({"soarPath": soar, "source": path}));
    c.ok("evaluate", json!({"expression": "watch 3"}));
    c.ok("soar/run", json!({"unit": "decision", "count": 3}));
    c.wait_event("stopped", Duration::from_secs(20));

    let list = c.ok("soar/rules", json!({}));
    let rules = list["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 96, "{list}");
    let fill = rules
        .iter()
        .find(|r| r["name"] == "water-jug*propose*fill")
        .unwrap();
    assert_eq!(fill["file"], path.as_str());
    assert_eq!(fill["role"], "propose");
    assert_eq!(fill["kind"], "user");
    assert!(fill["line"].as_u64().unwrap() > 1);
    assert!(
        rules
            .iter()
            .any(|r| r["kind"] == "default" && r["role"] == "elaborate")
    );

    let rule = c.ok("soar/rule", json!({"name": "water-jug*propose*fill"}));
    assert_eq!(rule["matches"]["complete"], 2, "{rule}");
    let inst = &rule["matches"]["instantiations"][0]["bindings"];
    assert_eq!(inst["<s>"], "S1", "{rule}");
    assert!(inst["<j>"].as_str().is_some(), "{rule}");
    assert!(
        rule["source"]
            .as_str()
            .unwrap()
            .starts_with("sp {water-jug*propose*fill")
    );
    assert_eq!(rule["line"], fill["line"]);
    assert!(!rule["history"].as_array().unwrap().is_empty(), "{rule}");

    let rule = c.ok("soar/rule", json!({"name": "water-jug*apply*empty"}));
    let failing: Vec<&Value> = rule["matches"]["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["failing"] == true)
        .collect();
    assert_eq!(failing[0]["text"], "(<s> ^operator <o>)", "{rule}");
    assert!(!failing[0]["left"].as_array().unwrap().is_empty(), "{rule}");

    let why = c.ok("soar/whyNot", json!({"pattern": "(<j> ^contents *)"}));
    let names: Vec<&str> = why["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["rule"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"water-jug*apply*fill"), "{why}");

    // Edit a rule in place and write it back to its file.
    let source = rule_source(&mut c, "water-jug*propose*fill");
    let edited = source.replace("^jug <j> +)", "^jug <j> + ^edited yes +)");
    assert_ne!(edited, source);
    let edit = c.ok(
        "soar/ruleEdit",
        json!({"text": edited, "writeToFile": true}),
    );
    assert_eq!(edit["written"], path.as_str(), "{edit}");
    assert!(
        std::fs::read_to_string(&agent_file)
            .unwrap()
            .contains("^edited yes")
    );
    let rule = c.ok("soar/rule", json!({"name": "water-jug*propose*fill"}));
    assert_eq!(rule["file"], path.as_str());
    assert!(rule["text"].as_str().unwrap().contains("^edited yes"));
    let bad = c.request("soar/ruleEdit", json!({"text": "sp {bad (state <s> -->)}"}));
    assert!(bad.is_err());

    c.ok(
        "soar/ruleBreak",
        json!({"name": "water-jug*apply*fill", "enable": true}),
    );
    let rule = c.ok("soar/rule", json!({"name": "water-jug*apply*fill"}));
    assert_eq!(rule["breakpoint"], true);
    c.ok("disconnect", json!({"terminateDebuggee": true}));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn rule_source(c: &mut Client, name: &str) -> String {
    let rule = c.ok("soar/rule", json!({"name": name}));
    rule["source"].as_str().unwrap().to_owned()
}

/// Stage 4 over SML: the history matches the kernel at each stop, earlier
/// decisions are rebuilt, and conditional breakpoints stop runs.
#[test]
fn history_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/agents/water-jug-lookahead.soar"
    );
    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));

    // Step a few times, then run: every stop checks the recording.
    for _ in 0..3 {
        c.ok("next", json!({}));
        c.wait_event("stopped", Duration::from_secs(20));
    }
    c.ok("soar/run", json!({"unit": "decision", "count": 9}));
    c.wait_event("stopped", Duration::from_secs(20));
    let hist = c.ok("soar/history", json!({}));
    assert_eq!(hist["last"], 12, "{hist}");
    assert_eq!(
        hist["gaps"],
        json!([]),
        "recording disagreed with the kernel"
    );
    let records = hist["records"].as_array().unwrap();
    let firings: u64 = records.iter().map(|r| r["firings"].as_u64().unwrap()).sum();
    assert!(firings > 12, "{hist}");
    // Watch 1: the visible trace has decisions but no firings or WMEs.
    let all = c.rows(json!({}));
    assert!(
        !all.iter()
            .any(|r| r["kind"] == "firing" || r["kind"] == "wmeAdd")
    );

    // Decision 5 rebuilt matches what the kernel showed at decision 5.
    let s = c.ok("soar/state", json!({"decision": 5}));
    let stack = s["stack"].as_array().unwrap();
    assert_eq!(stack.len(), 3, "{stack:?}");
    assert_eq!(stack[1]["impasse"], "operator tie");
    assert_eq!(stack[2]["impasse"], "operator no-change");
    let wmes = s["wmes"].as_array().unwrap();
    assert!(
        wmes.iter()
            .any(|w| w["id"] == "S3" && w["attr"] == "superstate" && w["value"] == "S2")
    );
    assert!(!s["added"].as_array().unwrap().is_empty());
    let now = c.ok("soar/state", json!({}));
    assert_ne!(now["wmes"], s["wmes"]);

    // A rule breakpoint and a WME breakpoint.
    c.ok(
        "soar/setBreakpoints",
        json!({"breakpoints": [{"kind": "rule", "name": "water-jug*apply*pour*"}]}),
    );
    c.ok("continue", json!({}));
    let stopped = c.wait_event("stopped", Duration::from_secs(30));
    assert_eq!(stopped["reason"], "breakpoint", "{stopped}");
    assert!(
        stopped["description"]
            .as_str()
            .unwrap()
            .contains("water-jug*apply*pour"),
        "{stopped}"
    );
    let at = stopped["soar"]["hits"][0]["decision"].as_u64().unwrap();
    let now = stopped["soar"]["decisions"]["1"].as_u64().unwrap();
    eprintln!("rule breakpoint hit at {at}, stopped at {now}");
    assert!(now >= at && now <= at + 2, "hit at {at}, stopped at {now}");
    let hist = c.ok("soar/history", json!({}));
    assert_eq!(hist["gaps"], json!([]), "{hist}");

    c.ok("soar/setBreakpoints", json!({"breakpoints": []}));
    c.ok("disconnect", json!({"terminateDebuggee": true}));
}

/// How fast a run goes while the history is recorded (decisions, firings
/// and WME changes traced), and without recording.
#[test]
fn recorded_run_speed() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/counter.soar");
    let mut c = Client::new();
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    for recording in [true, false] {
        c.ok("soar/setRecording", json!({"recording": recording}));
        let start = Instant::now();
        c.ok("soar/run", json!({"unit": "decision", "count": 200}));
        c.wait_event("stopped", Duration::from_secs(60));
        let rate = 200.0 / start.elapsed().as_secs_f64();
        eprintln!("recording {recording}: {rate:.0} decisions a second");
    }
    c.ok("disconnect", json!({}));
}

/// Fast Execution runs about as fast as Soar alone; the agent's writes
/// still reach the trace, and Stop still works.
#[test]
fn fast_execution_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/counter.soar");
    let mut c = Client::new();
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    c.ok(
        "evaluate",
        json!({"expression": "sp {say (state <s> ^count 3) --> (write |three| (crlf))}", "context": "repl"}),
    );
    c.ok("soar/setFast", json!({"fast": true}));
    let start = Instant::now();
    c.ok("soar/run", json!({"unit": "decision", "count": 5000}));
    let stopped = c.wait_event("stopped", Duration::from_secs(120));
    let elapsed = start.elapsed();
    assert_eq!(stopped["soar"]["decisions"]["1"], 5000, "{stopped}");
    let rate = 5000.0 / elapsed.as_secs_f64();
    eprintln!("Fast Execution: 5000 decisions in {elapsed:?}: {rate:.0} a second");
    assert!(
        rate > 2000.0,
        "fast run too slow: {rate:.0} decisions a second"
    );
    let rows = c.rows(json!({}));
    let texts: Vec<&str> = rows.iter().filter_map(|r| r["text"].as_str()).collect();
    assert!(texts.contains(&"three"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("O: ")), "{texts:?}");
    // Stop ends an unbounded run.
    c.ok("continue", json!({}));
    std::thread::sleep(Duration::from_millis(300));
    c.ok("pause", json!({}));
    c.wait_event("stopped", Duration::from_secs(30));
    c.ok("soar/setFast", json!({"fast": false}));
    c.ok("soar/run", json!({"unit": "decision", "count": 2}));
    c.wait_event("stopped", Duration::from_secs(30));
    let rows = c.rows(json!({}));
    assert!(
        rows.iter()
            .rev()
            .take(10)
            .any(|r| r["text"].as_str().is_some_and(|t| t.starts_with("O: "))),
        "{rows:?}"
    );
    c.ok("disconnect", json!({}));
}

#[test]
fn memories_and_learning_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agents/memories.soar");
    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    c.ok("launch", json!({"soarPath": soar}));
    for command in [
        "smem --enable",
        "epmem --set trigger dc",
        "epmem --enable",
        "rl --set learning on",
        "chunk always",
        &format!("source {agent}"),
    ] {
        let out = c.request("evaluate", json!({"expression": command}));
        eprintln!("{command}: {out:?}");
        out.unwrap_or_else(|e| panic!("{command} failed: {e}"));
    }

    let m = c.ok("soar/modules", json!({}));
    for module in ["smem", "epmem", "rl", "chunking"] {
        assert_eq!(m[module]["available"], true, "{module}: {m}");
        assert_eq!(m[module]["enabled"], true, "{module}: {m}");
    }
    assert_eq!(m["chunking"]["mode"], "always");
    assert_eq!(m["chunking"]["explainAll"], false);
    assert_eq!(m["smem"]["stats"][0][0], "Nodes", "{m}");
    // Before a run, nothing opens the memories' databases.
    assert_eq!(c.ok("soar/smem", json!({}))["total"], 0);
    c.ok("soar/setExplainAll", json!({"enabled": true}));
    // Start sampling RL values.
    let rl = c.ok("soar/rl", json!({}));
    assert_eq!(rl["values"].as_array().unwrap().len(), 2, "{rl}");

    c.ok("soar/run", json!({"unit": "decision", "count": 4}));
    c.wait_event("stopped", Duration::from_secs(20));
    c.ok("soar/run", json!({"unit": "forever"}));
    c.wait_event("stopped", Duration::from_secs(20));

    let all = c.ok("soar/smem", json!({}));
    assert_eq!(all["total"], 2, "{all}");
    let found = c.ok("soar/smem", json!({"query": "(<a> ^name alpha)"}));
    let alpha = &found["nodes"][0];
    assert!(alpha["id"].as_str().unwrap().starts_with('@'), "{found}");
    let one = c.ok("soar/smem", json!({"lti": alpha["id"]}));
    assert!(!one["nodes"].as_array().unwrap().is_empty(), "{one}");

    // The retrieval shows on the timeline and in the links.
    let h = c.ok("soar/history", json!({}));
    let events: Vec<String> = h["records"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["memory"].as_array().cloned().unwrap_or_default())
        .map(|e| e.as_str().unwrap().to_owned())
        .collect();
    assert!(events.contains(&"smem store".to_owned()), "{events:?}");
    assert!(events.contains(&"smem query".to_owned()), "{events:?}");
    assert!(events.contains(&"smem success".to_owned()), "{events:?}");
    let smem = c.ok("soar/smem", json!({}));
    assert!(
        !smem["links"][0]["result"].as_array().unwrap().is_empty(),
        "{smem}"
    );

    let m = c.ok("soar/modules", json!({}));
    assert_eq!(m["epmem"]["stats"][0][0], "Time", "{m}");
    assert!(m["smem"]["stats"].as_array().unwrap().len() > 2, "{m}");
    let ep = c.ok("soar/epmem", json!({"episode": 1}));
    assert!(ep["episodes"].as_u64().unwrap() >= 5, "{ep}");
    assert!(!ep["nodes"].as_array().unwrap().is_empty(), "{ep}");
    assert!(c.request("soar/epmem", json!({"episode": 100000})).is_err());

    let rl = c.ok("soar/rl", json!({}));
    let updates: u64 = rl["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["updates"].as_u64().unwrap())
        .sum();
    assert!(updates >= 7, "{rl}");
    assert!(rl["series"].as_array().unwrap().len() >= 2, "{rl}");

    let chunks = c.ok("soar/chunks", json!({}));
    let name = chunks["learned"][0].as_str().unwrap().to_owned();
    assert!(name.starts_with("chunk*tie*prefer-a"), "{chunks}");
    assert_eq!(chunks["explained"][0], name.as_str());
    let ex = c.ok("soar/explain", json!({"name": name}));
    assert_eq!(ex["explained"], true);
    assert!(ex["rule"].as_str().unwrap().contains(":chunk"), "{ex}");
    let titles: Vec<&str> = ex["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    assert!(titles.contains(&"Formation"), "{titles:?}");
    assert!(
        ex["sections"][1]["text"]
            .as_str()
            .unwrap()
            .contains("tie*prefer-a")
    );

    let s = c.ok("soar/stats", json!({}));
    assert_eq!(s["outcome"], "halted", "{s}");
    assert!(s["stats"]["decisions"].as_u64().unwrap() >= 9, "{s}");
    assert!(s["stats"]["firings"].as_u64().unwrap() > 20, "{s}");
    assert_eq!(s["chunksLearned"], 1);
    c.ok("disconnect", json!({}));
}

/// A checkpoint saved mid-run restores in a new kernel exactly: the same
/// working memory (timetags included), and the same random choices after.
#[test]
fn checkpoints_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/agents/water-jug-lookahead.soar"
    );
    let wm = |c: &mut Client| -> Vec<String> {
        let s = c.ok("soar/state", json!({"refresh": true}));
        let mut w: Vec<String> = s["wmes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| format!("{} {} {} {}", w["id"], w["attr"], w["value"], w["timetag"]))
            .collect();
        w.sort();
        w
    };
    let wait = Duration::from_secs(30);
    let mut a = Client::new();
    a.ok("initialize", json!({"adapterID": "soar"}));
    let body = a.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    assert_eq!(body["soar"]["checkpoints"], true);
    a.ok("soar/run", json!({"unit": "decision", "count": 6}));
    a.wait_event("stopped", wait);
    a.ok(
        "evaluate",
        json!({"expression": "sp {checkpoint*mark (state <s> ^superstate nil) --> (<s> ^marked yes)}"}),
    );
    a.ok("stepIn", json!({}));
    a.wait_event("stopped", wait);
    a.ok("soar/run", json!({"unit": "decision", "count": 5}));
    a.wait_event("stopped", wait);
    let dir = std::env::temp_dir().join(format!("csoar-checkpoint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("jug.json");
    let saved = a.ok(
        "soar/saveCheckpoint",
        json!({"path": path.to_str().unwrap()}),
    );
    assert!(saved["decision"].as_u64().unwrap() >= 10, "{saved}");
    let wm_a = wm(&mut a);
    assert!(wm_a.iter().any(|w| w.contains("marked")));

    let mut b = Client::new();
    b.ok("initialize", json!({"adapterID": "soar"}));
    let body = b.ok(
        "launch",
        json!({"soarPath": soar, "checkpoint": path.to_str().unwrap()}),
    );
    assert_eq!(body["soar"]["checkpoint"]["warnings"], json!([]), "{body}");
    let stopped = b.wait_event("stopped", wait);
    let id = body["soar"]["checkpoint"]["threadId"].to_string();
    assert_eq!(stopped["soar"]["decisions"][&id], saved["decision"]);
    assert_eq!(wm(&mut b), wm_a);

    for c in [&mut a, &mut b] {
        c.ok("soar/run", json!({"unit": "decision", "count": 25}));
        c.wait_event("stopped", wait);
    }
    assert_eq!(wm(&mut a), wm(&mut b));
    for c in [&mut a, &mut b] {
        c.ok("disconnect", json!({"terminateDebuggee": true}));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn datamap_over_sml() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    let agent_file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/agents/datamap/counter/rules.soar"
    );
    let mut c = Client::new();
    c.ok("launch", json!({"soarPath": soar, "source": agent_file}));
    let report = c.ok("soar/datamap", json!({}));
    assert_eq!(report["loaded"], true, "{report}");
    assert_eq!(report["rules"], 5, "{report}");
    c.ok("soar/run", json!({"unit": "decision", "count": 8}));
    c.wait_event("stopped", Duration::from_secs(60));
    let report = c.ok("soar/datamap", json!({"coverage": true}));
    let issues = report["issues"].as_array().unwrap();
    let find = |attr: &str| {
        issues
            .iter()
            .find(|i| i["attr"] == attr)
            .unwrap_or_else(|| panic!("no {attr} issue: {report}"))
            .clone()
    };
    let colour = find("colour");
    assert_eq!(colour["kind"], "attribute");
    assert_eq!(colour["rules"], json!(["count*colour"]));
    let count = find("count");
    assert_eq!(count["kind"], "value");
    assert_eq!(count["expected"], "an integer from 0 to 3");
    assert_eq!(count["rules"], json!(["count*up"]));
    assert_eq!(issues.len(), 2, "{report}");
    let never = &report["coverage"]["neverCreated"];
    assert_eq!(never[0]["path"], "top state ^unused", "{report}");
}

/// Soar-Rust's `soar-sml` (0.0.7 or later), started by "Start Soar-Rust":
/// stepping back over SML with the kernel's own snapshots. Set `SOAR_SML`
/// to the program (or its folder) to run this test.
#[test]
fn soar_rust_steps_back_over_sml() {
    let Ok(soar_sml) = std::env::var("SOAR_SML") else {
        eprintln!("skipped: set SOAR_SML to Soar-Rust's soar-sml program to run this test");
        return;
    };
    let dir = std::env::temp_dir().join(format!("soar-sml-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("count.soar");
    std::fs::write(
        &file,
        r#"
sp {propose*init (state <s> ^superstate nil -^count) --> (<s> ^operator <o> + =) (<o> ^name init)}
sp {apply*init (state <s> ^operator.name init) --> (<s> ^count 0)}
sp {propose*inc (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name inc ^n <c>)}
sp {propose*dec (state <s> ^count <c>) --> (<s> ^operator <o> + =) (<o> ^name dec ^n <c>)}
sp {apply*inc (state <s> ^operator <o> ^count <c>) (<o> ^name inc) --> (<s> ^count <c> - (+ <c> 1))}
sp {apply*dec (state <s> ^operator <o> ^count <c>) (<o> ^name dec) --> (<s> ^count <c> - (- <c> 1))}
"#,
    )
    .unwrap();
    let wait = Duration::from_secs(30);
    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    let body = c.ok(
        "launch",
        json!({"kernel": "soar-rust", "soarRustPath": soar_sml, "source": file.to_str().unwrap(), "snapshotEvery": 4}),
    );
    let kernel = body["soar"]["kernel"].as_str().unwrap();
    assert!(
        kernel.starts_with("Soar-Rust 0.") && !kernel.contains("embedded"),
        "{body}"
    );
    let caps = c.wait_event("capabilities", wait);
    assert_eq!(caps["capabilities"]["supportsStepBack"], true);
    let ops = |hist: &Value| -> Vec<String> {
        hist["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["lines"][0]["name"].as_str().unwrap_or("").to_owned())
            .collect()
    };
    let wm = |c: &mut Client| -> Vec<String> {
        let s = c.ok("soar/state", json!({"refresh": true}));
        let mut w: Vec<String> = s["wmes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| format!("{} {} {} {}", w["id"], w["attr"], w["value"], w["timetag"]))
            .collect();
        w.sort();
        w
    };

    c.ok("soar/run", json!({"unit": "decision", "count": 10}));
    c.wait_event("stopped", wait);
    let first = c.ok("soar/history", json!({}));
    assert_eq!(first["last"], 10, "{first}");
    let wm10 = wm(&mut c);

    // One decision back, then forward again: the same working memory.
    c.ok("stepBack", json!({}));
    let stopped = c.wait_event("stopped", wait);
    assert_eq!(stopped["reason"], "step");
    assert_eq!(stopped["soar"]["decisions"]["1"], 9, "{stopped}");

    // Back to 3, then on to 10: the same operators (random choices included).
    let r = c.ok("soar/restoreTo", json!({"decision": 3}));
    assert_eq!(r["decision"], 3);
    c.wait_event("stopped", wait);
    c.ok("soar/run", json!({"unit": "decision", "count": 7}));
    c.wait_event("stopped", wait);
    let again = c.ok("soar/history", json!({}));
    assert_eq!(ops(&again), ops(&first), "{again}");
    assert_eq!(wm(&mut c), wm10);
    let snaps = c.ok("soar/snapshots", json!({}));
    assert_eq!(snaps["earliest"], 0, "{snaps}");
    c.ok("disconnect", json!({"terminateDebuggee": true}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sends one SML call on a connection of its own and returns the reply.
fn raw_sml_call(port: u16, command: &str) -> soar_debugger_core::sml::xml::Element {
    use soar_debugger_core::sml::xml;
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let msg = xml::call(1, command, false, &[]);
    s.write_all(&(msg.len() as u32).to_be_bytes()).unwrap();
    s.write_all(msg.as_bytes()).unwrap();
    loop {
        let mut len = [0u8; 4];
        s.read_exact(&mut len).unwrap();
        let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut body).unwrap();
        let text = String::from_utf8_lossy(&body).into_owned();
        if xml::root_attr(&text, "doctype") == Some("response") {
            return xml::Element::parse(&text).unwrap();
        }
    }
}

/// An application that calls `Agent::SpawnDebugger` waits for a connection
/// named "java-debugger" whose status is "ready" (what the Soar Java
/// Debugger sets); the debugger must set the same when it attaches.
fn answers_as_java_debugger(kernel: soar_debugger_core::launch::LaunchedKernel) {
    let port = kernel.port;
    let mut c = Client::new();
    c.ok("initialize", json!({"adapterID": "soar"}));
    c.ok("attach", json!({"host": "127.0.0.1", "port": port}));
    let reply = raw_sml_call(port, "get_connections");
    let text = format!("{reply:?}");
    fn find<'a>(
        e: &'a soar_debugger_core::sml::xml::Element,
        out: &mut Vec<&'a soar_debugger_core::sml::xml::Element>,
    ) {
        if e.name == "connection" {
            out.push(e);
        }
        for k in &e.children {
            find(k, out);
        }
    }
    let mut connections = Vec::new();
    find(&reply, &mut connections);
    assert!(
        connections
            .iter()
            .any(|k| k.attr("name") == Some("java-debugger")
                && k.attr("status") == Some("ready")
                && k.attr("agent-status") == Some("ready")),
        "no ready java-debugger connection: {text}"
    );
    c.ok("disconnect", json!({}));
    drop(kernel);
}

#[test]
fn soar_9_6_sees_a_java_debugger() {
    let Ok(soar) = std::env::var("SOAR_BIN") else {
        eprintln!("skipped: set SOAR_BIN to a Soar 9.6 `soar` program to run this test");
        return;
    };
    answers_as_java_debugger(
        soar_debugger_core::launch::LaunchedKernel::start(&soar, None).unwrap(),
    );
}

#[test]
fn soar_rust_sees_a_java_debugger() {
    let Ok(soar_sml) = std::env::var("SOAR_SML") else {
        eprintln!("skipped: set SOAR_SML to Soar-Rust's soar-sml program to run this test");
        return;
    };
    answers_as_java_debugger(
        soar_debugger_core::launch::LaunchedKernel::start_soar_sml(
            std::path::Path::new(&soar_sml),
            "soar",
        )
        .unwrap(),
    );
}
