//! Starting a kernel for the debugger to attach to.
//!
//! Soar 9.6 ships a command-line program, `soar`, that with `-l` creates a
//! kernel listening for SML connections. The debugger starts it on a free
//! port and waits until the port accepts connections; then it attaches as it
//! would to any other kernel. The port is SML's own (12121) when it is free,
//! since Visual Soar connects to no other. The program exits when its standard input
//! closes, so the debugger keeps that open for as long as it wants the
//! kernel. (Its standard output is not used: piped, it is buffered.)
//!
//! Soar-Rust's kernel program is `soar-sml` (`soar-sml.exe` on Windows),
//! started as `soar-sml --port N --agent NAME`. The debugger looks for the
//! newest installed copy ([`find_soar_sml`]), so a new Soar-Rust release is
//! used as soon as it is unpacked, without a new debugger.

use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::adapter::AdapterError;
use crate::sml::DEFAULT_PORT;

/// A kernel process the debugger started. Dropping it stops the process.
pub struct LaunchedKernel {
    child: Child,
    _stdin: Option<ChildStdin>,
    pub port: u16,
    _default_port: Option<DefaultPort>,
}

impl LaunchedKernel {
    /// Starts `soar -l -p port` (on 12121 or else a free port if none is given) and waits
    /// until the kernel accepts connections. `soar_path` may name the
    /// program itself or a Soar install folder (the program is then looked
    /// for in it, its `bin` and its `out` folder).
    ///
    /// A free port can be taken by another program before the kernel binds
    /// it (then the kernel exits); with no port given, the debugger tries
    /// again on another port.
    pub fn start(soar_path: &str, port: Option<u16>) -> Result<LaunchedKernel, AdapterError> {
        let program = resolve_program(soar_path);
        Self::start_with(&program, soar_path, port, |port| {
            vec!["-l".into(), "-p".into(), port.to_string()]
        })
    }

    /// Starts Soar-Rust's `soar-sml` with one agent, `agent`, on 12121
    /// or else a free port, and waits until it accepts connections.
    pub fn start_soar_sml(program: &Path, agent: &str) -> Result<LaunchedKernel, AdapterError> {
        let label = program.display().to_string();
        let agent = agent.to_owned();
        Self::start_with(program, &label, None, move |port| {
            vec![
                "--port".into(),
                port.to_string(),
                "--agent".into(),
                agent.clone(),
            ]
        })
    }

    fn start_with(
        program: &Path,
        label: &str,
        port: Option<u16>,
        args: impl Fn(u16) -> Vec<String>,
    ) -> Result<LaunchedKernel, AdapterError> {
        if let Some(port) = port {
            return Self::start_on(program, label, port, &args(port)).map_err(|(e, _)| e);
        }
        let mut attempts = 0;
        loop {
            attempts += 1;
            // Held until the kernel stops, or fails to start.
            let default = (attempts == 1).then(DefaultPort::claim).flatten();
            let port = match default {
                Some(_) => DEFAULT_PORT,
                None => free_port()?,
            };
            match Self::start_on(program, label, port, &args(port)) {
                Ok(mut k) => {
                    k._default_port = default;
                    return Ok(k);
                }
                Err((_, true)) if attempts < 3 => continue,
                Err((e, _)) => return Err(e),
            }
        }
    }

    /// Starts the kernel on `port`. An error says whether the kernel exited
    /// after starting (which a busy port causes).
    fn start_on(
        program: &Path,
        soar_path: &str,
        port: u16,
        args: &[String],
    ) -> Result<LaunchedKernel, (AdapterError, bool)> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            // No console window for the kernel.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|e| {
            (
                AdapterError::Connect(format!("could not start {soar_path}: {e}")),
                false,
            )
        })?;
        let stdin = child.stdin.take();
        let mut launched = LaunchedKernel {
            child,
            _stdin: stdin,
            port,
            _default_port: None,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if !launched.is_running() {
                return Err((
                    AdapterError::Connect(format!("{soar_path} exited at startup")),
                    true,
                ));
            }
            // A probe connection is harmless: the kernel drops it when it
            // closes. The port is in the ephemeral range, so before the
            // kernel listens a probe can connect to itself (TCP simultaneous
            // open, local address = peer address); that is not the kernel.
            if let Ok(probe) = TcpStream::connect(("127.0.0.1", port))
                && probe.local_addr().ok() != probe.peer_addr().ok()
            {
                // The probe may have reached another kernel that holds the
                // port, while this one fails to bind it and exits.
                std::thread::sleep(Duration::from_millis(200));
                if !launched.is_running() {
                    return Err((
                        AdapterError::Connect(format!("{soar_path} exited at startup")),
                        true,
                    ));
                }
                return Ok(launched);
            }
            if Instant::now() > deadline {
                return Err((
                    AdapterError::Connect(format!(
                        "{soar_path} did not start listening on port {port}"
                    )),
                    false,
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether the process is still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for LaunchedKernel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The program to run for `soar_path`: itself, unless it is a folder that
/// holds Soar's command-line program (directly, or in `bin` or `out`).
pub fn resolve_program(soar_path: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(soar_path);
    if path.is_dir() {
        let exe = if cfg!(windows) { "soar.exe" } else { "soar" };
        for sub in ["", "bin", "out"] {
            let candidate = path.join(sub).join(exe);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    path.to_path_buf()
}

/// The program file name of Soar-Rust's kernel.
const SOAR_SML: &str = if cfg!(windows) {
    "soar-sml.exe"
} else {
    "soar-sml"
};

/// An installed `soar-sml` and its version, when it can be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoarSml {
    pub program: PathBuf,
    pub version: Option<(u32, u32, u32)>,
}

/// The newest installed `soar-sml`.
///
/// `hint` is the user's choice: the program itself, or a folder that holds it
/// (directly, or in `SoarRust`, `bin` or `target/release`). With no hint, the
/// debugger looks in `SOAR_RUST_HOME`, on the `PATH`, and in the usual places
/// a release is unpacked or built (the home folder, Downloads, Desktop,
/// Documents, OneDrive, GitHub, Program Files and their folders whose names
/// mention Soar, two levels down). Of those found, the one with the highest
/// version wins (read from the `README.txt` a release has beside the program,
/// or from a folder name such as `soar-rust-0.0.7-...`), then the newest file.
pub fn find_soar_sml(hint: Option<&str>) -> Option<SoarSml> {
    find_soar_sml_in(hint, &search_roots(), true)
}

/// [`find_soar_sml`] over the given places (and the `PATH` with `path`).
fn find_soar_sml_in(hint: Option<&str>, roots: &[PathBuf], path: bool) -> Option<SoarSml> {
    let mut found: Vec<PathBuf> = Vec::new();
    match hint.map(str::trim).filter(|h| !h.is_empty()) {
        Some(h) => {
            let p = Path::new(h);
            if p.is_file() {
                found.push(p.to_path_buf());
            } else {
                program_in(p, &mut found);
            }
        }
        None => {
            for root in roots {
                program_in(root, &mut found);
                for child in soar_folders(root) {
                    program_in(&child, &mut found);
                    for grandchild in soar_folders(&child) {
                        program_in(&grandchild, &mut found);
                    }
                }
            }
            if let Some(path) = std::env::var_os("PATH").filter(|_| path) {
                for dir in std::env::split_paths(&path) {
                    let p = dir.join(SOAR_SML);
                    if p.is_file() {
                        found.push(p);
                    }
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
        .into_iter()
        .map(|program| SoarSml {
            version: soar_sml_version(&program),
            program,
        })
        .max_by_key(|s| {
            let modified = std::fs::metadata(&s.program)
                .and_then(|m| m.modified())
                .ok();
            (s.version, modified)
        })
}

/// Adds the `soar-sml` in `dir` (or in its `SoarRust`, `bin` or
/// `target/release` folder) to `found`.
fn program_in(dir: &Path, found: &mut Vec<PathBuf>) {
    for sub in ["", "SoarRust", "bin", "target/release"] {
        let p = dir.join(sub).join(SOAR_SML);
        if p.is_file() {
            found.push(p);
        }
    }
}

/// Where Soar-Rust is usually unpacked or built.
fn search_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(h) = std::env::var_os("SOAR_RUST_HOME") {
        roots.push(PathBuf::from(h));
    }
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(home) = home {
        for sub in [
            "",
            "Downloads",
            "Desktop",
            "Documents",
            "GitHub",
            "OneDrive",
            "OneDrive/Desktop",
            "OneDrive/Documents",
            "OneDrive/GitHub",
            "OneDrive/Downloads",
        ] {
            roots.push(home.join(sub));
        }
    }
    if cfg!(windows) {
        for v in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(p) = std::env::var_os(v) {
                roots.push(PathBuf::from(p));
            }
        }
        roots.push(PathBuf::from("C:\\"));
    } else {
        roots.push(PathBuf::from("/opt"));
        roots.push(PathBuf::from("/usr/local"));
    }
    roots
}

/// The folders in `dir` whose names mention Soar.
fn soar_folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .take(2000)
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .to_lowercase()
                .contains("soar")
        })
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// A `soar-sml`'s version: from the first line of the release's `README.txt`
/// beside it (`Soar-Rust 0.0.7 for Windows ...`), or from a folder name on
/// its path (`soar-rust-0.0.7-windows-x86_64`).
pub fn soar_sml_version(program: &Path) -> Option<(u32, u32, u32)> {
    let dir = program.parent()?;
    if let Ok(text) = std::fs::read_to_string(dir.join("README.txt"))
        && let Some(first) = text.lines().next()
        && first.contains("Rust")
        && let Some(v) = first.split_whitespace().find_map(parse_version)
    {
        return Some(v);
    }
    program
        .ancestors()
        .skip(1)
        .take(4)
        .filter_map(|a| a.file_name())
        .find_map(|n| {
            n.to_string_lossy()
                .split(['-', '_', ' '])
                .find_map(parse_version)
        })
}

/// `0.0.7` (or `v0.0.7`) as numbers.
fn parse_version(word: &str) -> Option<(u32, u32, u32)> {
    let word = word.strip_prefix('v').unwrap_or(word);
    let mut parts = word.split('.').map(|p| p.parse::<u32>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// The claim of one of this process's kernels to port 12121. Two started at
/// the same moment could both find it free, and a kernel that then cannot
/// have it does not always exit.
struct DefaultPort;

static DEFAULT_PORT_CLAIMED: AtomicBool = AtomicBool::new(false);

impl DefaultPort {
    /// The claim, if no program has the port. Soar shares its port on
    /// Windows (`SO_REUSEADDR`), so a second kernel there would not fail to
    /// start; hence the attempt to connect.
    fn claim() -> Option<DefaultPort> {
        if DEFAULT_PORT_CLAIMED.swap(true, Ordering::SeqCst) {
            return None;
        }
        let claim = DefaultPort;
        let free = TcpStream::connect(("127.0.0.1", DEFAULT_PORT)).is_err()
            && TcpListener::bind(("127.0.0.1", DEFAULT_PORT)).is_ok();
        free.then_some(claim)
    }
}

impl Drop for DefaultPort {
    fn drop(&mut self) {
        DEFAULT_PORT_CLAIMED.store(false, Ordering::SeqCst);
    }
}

/// A port that is free now, below the range the system hands out for
/// outgoing connections (which could take it before the kernel binds it).
///
/// Ports already handed out by this process are never handed out again, so
/// kernels started at the same moment (tests run in parallel, or several
/// agents) cannot pick the same port: the second kernel would then fail to
/// bind and exit, while the probe reached the first kernel, and the second
/// launch would end up talking to a kernel that goes away.
fn free_port() -> Result<u16, AdapterError> {
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU32;
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static GIVEN: Mutex<Option<HashSet<u16>>> = Mutex::new(None);

    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
        ^ std::process::id().wrapping_mul(2_654_435_761)
        ^ call.wrapping_mul(40_503);
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    let given = given.get_or_insert_with(HashSet::new);
    for i in 0..50u32 {
        let port = 20_000 + (seed.wrapping_add(i.wrapping_mul(7919)) % 12_000) as u16;
        if !given.contains(&port) && TcpListener::bind(("127.0.0.1", port)).is_ok() {
            given.insert(port);
            return Ok(port);
        }
    }
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| AdapterError::Connect(format!("no free port: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_free_port() {
        assert!(free_port().unwrap() > 0);
    }

    #[test]
    fn only_one_kernel_has_the_default_port() {
        // Another program may have it where the tests run.
        if let Some(claim) = DefaultPort::claim() {
            assert!(DefaultPort::claim().is_none());
            drop(claim);
            assert!(DefaultPort::claim().is_some());
        }
    }

    #[test]
    fn never_hands_out_a_port_twice() {
        let ports: Vec<u16> = (0..200).map(|_| free_port().unwrap()).collect();
        let distinct: std::collections::HashSet<_> = ports.iter().collect();
        assert_eq!(distinct.len(), ports.len());
    }

    #[test]
    fn finds_the_program_in_an_install_folder() {
        let dir = std::env::temp_dir().join(format!("soar-install-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join(if cfg!(windows) { "soar.exe" } else { "soar" });
        std::fs::write(&exe, "").unwrap();
        assert_eq!(resolve_program(dir.to_str().unwrap()), exe);
        assert_eq!(resolve_program("soar"), std::path::PathBuf::from("soar"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_the_newest_soar_sml() {
        let dir = std::env::temp_dir().join(format!("soar-rust-find-{}", std::process::id()));
        let old = dir.join("soar-rust-0.0.6-windows-x86_64").join("SoarRust");
        let new = dir.join("SoarRust-latest");
        for (d, readme) in [
            (&old, None),
            (&new, Some("Soar-Rust 0.0.7 for Windows (x86-64)\r\n")),
        ] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(SOAR_SML), "").unwrap();
            if let Some(r) = readme {
                std::fs::write(d.join("README.txt"), r).unwrap();
            }
        }
        assert_eq!(soar_sml_version(&old.join(SOAR_SML)), Some((0, 0, 6)));
        assert_eq!(soar_sml_version(&new.join(SOAR_SML)), Some((0, 0, 7)));
        // A folder given by the user: the program in it.
        let f = find_soar_sml(Some(new.to_str().unwrap())).unwrap();
        assert_eq!(f.program, new.join(SOAR_SML));
        // Searching: the highest version among those found.
        let f = find_soar_sml_in(None, std::slice::from_ref(&dir), false).unwrap();
        assert_eq!(f.version, Some((0, 0, 7)));
        assert_eq!(f.program, new.join(SOAR_SML));
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_a_missing_program() {
        let err = LaunchedKernel::start("/no/such/soar", None).err().unwrap();
        assert!(err.to_string().contains("could not start"), "{err}");
    }
}
