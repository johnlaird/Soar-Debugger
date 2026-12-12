//! Checkpoints: an agent's state saved to a file, to be restored in a later
//! run of the debugger.
//!
//! No kernel the debugger runs can write its state to a file: Soar 9.6 has
//! no such command, and the embedded kernels' snapshots are copies in
//! memory that cannot be serialized without changes to Soar-Rust. So a
//! checkpoint is a *recipe*: everything the debugger did to the agent since
//! it created it (the files sourced, rules edited, commands typed, each with
//! the decision and phase at which it was done), the random seed, the
//! working directory, and the decision and phase to reach. Restoring starts
//! a fresh kernel of the same kind and replays the recipe silently, which
//! puts the agent where it was, exactly, provided that:
//!
//! - the debugger started the kernel (an attached kernel may have had
//!   input from an environment the debugger never saw);
//! - the files sourced are unchanged (the checkpoint keeps a fingerprint of
//!   each and warns when one differs);
//! - the agent keeps no state outside the kernel, such as semantic or
//!   episodic memory in a database file, which the replay reads as it is
//!   now.
//!
//! Replaying costs about as long as running the agent there without the
//! trace.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::history;

/// What a checkpoint file says it is.
pub const FORMAT: &str = "soar-debugger-checkpoint";
/// The checkpoint format's version.
pub const FORMAT_VERSION: u32 = 1;

/// Something done to the agent, and where in its run it was done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub decision: u64,
    /// The phase that would run next, if the kernel reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub command: String,
}

/// Everything done to an agent since the debugger created it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Journal {
    /// The seed the debugger gave the random-number generator, if it gave
    /// one (the embedded kernels start from a fixed seed of their own).
    pub seed: Option<u32>,
    /// The kernel's working directory when the agent was created.
    pub cwd: Option<String>,
    pub steps: Vec<Step>,
}

impl Journal {
    /// Forgets what was done after `decision`, for an agent put back there
    /// (only since the last `init-soar`, which restarts the count).
    pub fn rewind(&mut self, decision: u64) {
        let epoch = self
            .steps
            .iter()
            .rposition(|s| history::resets_agent(&s.command))
            .map_or(0, |i| i + 1);
        let mut i = 0;
        self.steps.retain(|s| {
            let keep = i < epoch || s.decision <= decision;
            i += 1;
            keep
        });
    }
}

/// Whether a command changes the agent in a way a replay must repeat.
/// Runs are not steps (the replay runs to each step's decision); neither
/// are reads, trace settings or stops.
pub fn is_journaled(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    match words.as_slice() {
        [] => false,
        [
            "run" | "step" | "d" | "e" | "stop-soar" | "stop" | "interrupt" | "exit" | "quit",
            ..,
        ] => false,
        ["trace" | "watch" | "w", ..] => false,
        // Defining an alias changes what later commands mean.
        ["alias", _, _, ..] => true,
        ["explain", "all", _, ..] => true,
        _ => !history::is_read_only(command),
    }
}

/// A source file's size and fingerprint when the checkpoint was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStamp {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

impl FileStamp {
    /// Stamps a file as it is now (no size or fingerprint if unreadable).
    pub fn of(path: &str, cwd: Option<&str>) -> Self {
        match std::fs::read(resolve(path, cwd)) {
            Ok(bytes) => Self {
                path: path.to_owned(),
                size: Some(bytes.len() as u64),
                fingerprint: Some(fingerprint(&bytes)),
            },
            Err(_) => Self {
                path: path.to_owned(),
                size: None,
                fingerprint: None,
            },
        }
    }
}

fn resolve(path: &str, cwd: Option<&str>) -> PathBuf {
    let p = Path::new(path);
    match cwd {
        Some(dir) if p.is_relative() => Path::new(dir).join(p),
        _ => p.to_path_buf(),
    }
}

/// FNV-1a, 64 bits, as hex: enough to notice an edited file.
fn fingerprint(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The file a `source` command names, without braces or quotes.
pub fn sourced_file(command: &str) -> Option<String> {
    let rest = command.trim().strip_prefix("source")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    // Options such as `-v` come before the file.
    let mut rest = rest.trim_start();
    while rest.starts_with('-') {
        rest = rest
            .split_once(char::is_whitespace)
            .map_or("", |(_, r)| r)
            .trim_start();
    }
    let path = if let Some(r) = rest.strip_prefix('{') {
        r.split_once('}').map_or(r, |(p, _)| p)
    } else if let Some(r) = rest.strip_prefix('"') {
        r.split_once('"').map_or(r, |(p, _)| p)
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    (!path.is_empty()).then(|| path.to_owned())
}

/// A checkpoint file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub format: String,
    pub version: u32,
    /// The kind of kernel to restore into: `csoar`, `soar-rust` or
    /// `soar-rust-lite`.
    pub kernel: String,
    /// The kernel's own name and version, for the reader.
    pub kernel_name: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Where the agent was: the decision count, and the phase to run next.
    pub decision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Seconds since 1970 (UTC) when saved.
    pub saved: u64,
    #[serde(default)]
    pub files: Vec<FileStamp>,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Checkpoint {
    /// A checkpoint of an agent with this journal, now at `decision`.
    pub fn new(
        kernel: &str,
        kernel_name: &str,
        agent: &str,
        journal: &Journal,
        decision: u64,
        phase: Option<&str>,
    ) -> Self {
        let mut files: Vec<FileStamp> = Vec::new();
        for step in &journal.steps {
            if let Some(path) = sourced_file(&step.command)
                && !files.iter().any(|f| f.path == path)
            {
                files.push(FileStamp::of(&path, journal.cwd.as_deref()));
            }
        }
        let saved = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut cp = Self {
            format: FORMAT.to_owned(),
            version: FORMAT_VERSION,
            kernel: kernel.to_owned(),
            kernel_name: kernel_name.to_owned(),
            agent: agent.to_owned(),
            seed: journal.seed,
            cwd: journal.cwd.clone(),
            decision,
            phase: phase.map(str::to_owned),
            saved,
            files,
            steps: journal.steps.clone(),
            warnings: Vec::new(),
        };
        cp.warnings = cp.external_state();
        cp
    }

    /// Warnings about state the replay cannot bring back: memories kept in
    /// database files.
    fn external_state(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        for (module, name) in [("smem", "semantic"), ("epmem", "episodic")] {
            let on_disk = self.steps.iter().any(|s| {
                let w: Vec<&str> = s.command.split_whitespace().collect();
                w.first() == Some(&module)
                    && w.windows(2)
                        .any(|p| matches!(p, ["database", "file"] | ["path", _]))
            });
            if on_disk {
                warnings.push(format!(
                    "The agent keeps {name} memory in a database file. Restoring replays the run \
                     and reads that file as it is then, so the restored {name} memory can differ."
                ));
            }
        }
        warnings
    }

    /// Reads a checkpoint file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let cp: Self = serde_json::from_str(&text)
            .map_err(|e| format!("{} is not a checkpoint: {e}", path.display()))?;
        if cp.format != FORMAT {
            return Err(format!(
                "{} is not a Soar debugger checkpoint",
                path.display()
            ));
        }
        if cp.version > FORMAT_VERSION {
            return Err(format!(
                "{} was saved by a newer debugger (format {}); this one reads format {FORMAT_VERSION}",
                path.display(),
                cp.version
            ));
        }
        Ok(cp)
    }

    /// Writes the checkpoint as JSON.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The source files that differ from when the checkpoint was saved.
    pub fn changed_files(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| {
                f.fingerprint.is_some() && FileStamp::of(&f.path, self.cwd.as_deref()) != **f
            })
            .map(|f| f.path.clone())
            .collect()
    }

    /// The journal an agent restored from this checkpoint continues.
    pub fn journal(&self) -> Journal {
        Journal {
            seed: self.seed,
            cwd: self.cwd.clone(),
            steps: self.steps.clone(),
        }
    }
}

/// A seed for a new agent's random-number generator.
pub fn new_seed() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    // Soar reads the seed as a signed 32-bit number on some builds: stay
    // below 2^31.
    (h.finish() as u32) & 0x7fff_ffff
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(decision: u64, command: &str) -> Step {
        Step {
            decision,
            phase: None,
            command: command.to_owned(),
        }
    }

    #[test]
    fn journals_changes_not_runs_or_reads() {
        for c in [
            "source a.soar",
            "sp {r (state <s>) --> (<s> ^a b)}",
            "excise r",
            "init-soar",
            "smem --add {(@1 ^a b)}",
            "alias go run 5",
            "srand 3",
            "explain all on",
            "cd /tmp",
        ] {
            assert!(is_journaled(c), "{c}");
        }
        for c in [
            "run 5",
            "step",
            "print s1",
            "trace -w",
            "watch 5",
            "matches r",
            "alias",
            "stats",
            "stop-soar",
            "",
        ] {
            assert!(!is_journaled(c), "{c}");
        }
    }

    #[test]
    fn finds_sourced_files() {
        assert_eq!(sourced_file("source a.soar").as_deref(), Some("a.soar"));
        assert_eq!(
            sourced_file("source {C:/My Agents/a.soar}").as_deref(),
            Some("C:/My Agents/a.soar")
        );
        assert_eq!(
            sourced_file("source -v \"x y.soar\"").as_deref(),
            Some("x y.soar")
        );
        assert_eq!(sourced_file("sourcery"), None);
        assert_eq!(sourced_file("print source"), None);
    }

    #[test]
    fn rewinds_only_the_current_epoch() {
        let mut j = Journal {
            steps: vec![
                step(0, "source a.soar"),
                step(9, "sp {x}"),
                step(12, "init-soar"),
                step(2, "sp {y}"),
                step(7, "sp {z}"),
            ],
            ..Journal::default()
        };
        j.rewind(4);
        let cmds: Vec<&str> = j.steps.iter().map(|s| s.command.as_str()).collect();
        assert_eq!(cmds, ["source a.soar", "sp {x}", "init-soar", "sp {y}"]);
    }

    #[test]
    fn saves_loads_and_notices_edits() {
        let dir = std::env::temp_dir().join(format!("soar-cp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let agent = dir.join("a.soar");
        std::fs::write(&agent, "sp {a (state <s>) --> (<s> ^a b)}\n").unwrap();
        let journal = Journal {
            seed: Some(42),
            cwd: Some(dir.display().to_string()),
            steps: vec![
                step(0, "source a.soar"),
                step(3, "smem --set database file"),
            ],
        };
        let cp = Checkpoint::new("csoar", "Soar 9.6.5", "soar", &journal, 10, Some("input"));
        assert_eq!(cp.files.len(), 1);
        assert_eq!(cp.warnings.len(), 1, "{:?}", cp.warnings);
        let file = dir.join("cp.json");
        cp.save(&file).unwrap();
        let back = Checkpoint::load(&file).unwrap();
        assert_eq!(back, cp);
        assert_eq!(back.journal(), journal);
        assert!(back.changed_files().is_empty());
        std::fs::write(&agent, "sp {a (state <s>) --> (<s> ^a c)}\n").unwrap();
        assert_eq!(back.changed_files(), ["a.soar"]);
        std::fs::write(&file, "{\"format\":\"other\"}").unwrap();
        assert!(Checkpoint::load(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn seeds_fit_in_31_bits() {
        assert!(new_seed() < 1 << 31);
    }
}
