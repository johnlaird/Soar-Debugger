//! Starting a kernel for the debugger to attach to.
//!
//! Soar 9.6 ships a command-line program, `soar`, that with `-l` creates a
//! kernel listening for SML connections. The debugger starts it on a free
//! port and waits until the port accepts connections; then it attaches as it
//! would to any other kernel. The program exits when its standard input
//! closes, so the debugger keeps that open for as long as it wants the
//! kernel. (Its standard output is not used: piped, it is buffered.)

use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use crate::adapter::AdapterError;

/// A kernel process the debugger started. Dropping it stops the process.
pub struct LaunchedKernel {
    child: Child,
    _stdin: Option<ChildStdin>,
    pub port: u16,
}

impl LaunchedKernel {
    /// Starts `soar -l -p port` (on a free port if none is given) and waits
    /// until the kernel accepts connections. `soar_path` may name the
    /// program itself or a Soar install folder (the program is then looked
    /// for in it, its `bin` and its `out` folder).
    ///
    /// A free port can be taken by another program before the kernel binds
    /// it (then the kernel exits); with no port given, the debugger tries
    /// again on another port.
    pub fn start(soar_path: &str, port: Option<u16>) -> Result<LaunchedKernel, AdapterError> {
        if let Some(port) = port {
            return Self::start_on(soar_path, port).map_err(|(e, _)| e);
        }
        let mut attempts = 0;
        loop {
            attempts += 1;
            match Self::start_on(soar_path, free_port()?) {
                Ok(k) => return Ok(k),
                Err((_, true)) if attempts < 3 => continue,
                Err((e, _)) => return Err(e),
            }
        }
    }

    /// Starts the kernel on `port`. An error says whether the kernel exited
    /// after starting (which a busy port causes).
    fn start_on(soar_path: &str, port: u16) -> Result<LaunchedKernel, (AdapterError, bool)> {
        let program = resolve_program(soar_path);
        let mut child = Command::new(&program)
            .arg("-l")
            .arg("-p")
            .arg(port.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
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
    use std::sync::atomic::{AtomicU32, Ordering};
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
    fn reports_a_missing_program() {
        let err = LaunchedKernel::start("/no/such/soar", None).err().unwrap();
        assert!(err.to_string().contains("could not start"), "{err}");
    }
}
