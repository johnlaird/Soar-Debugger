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
    /// until the kernel accepts connections.
    pub fn start(soar_path: &str, port: Option<u16>) -> Result<LaunchedKernel, AdapterError> {
        let port = match port {
            Some(p) => p,
            None => free_port()?,
        };
        let mut child = Command::new(soar_path)
            .arg("-l")
            .arg("-p")
            .arg(port.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AdapterError::Connect(format!("could not start {soar_path}: {e}")))?;
        let stdin = child.stdin.take();
        let mut launched = LaunchedKernel {
            child,
            _stdin: stdin,
            port,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if !launched.is_running() {
                return Err(AdapterError::Connect(format!(
                    "{soar_path} exited at startup"
                )));
            }
            // A probe connection is harmless: the kernel drops it when it
            // closes. The port is in the ephemeral range, so before the
            // kernel listens a probe can connect to itself (TCP simultaneous
            // open, local address = peer address); that is not the kernel.
            if let Ok(probe) = TcpStream::connect(("127.0.0.1", port))
                && probe.local_addr().ok() != probe.peer_addr().ok()
            {
                return Ok(launched);
            }
            if Instant::now() > deadline {
                return Err(AdapterError::Connect(format!(
                    "{soar_path} did not start listening on port {port}"
                )));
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

fn free_port() -> Result<u16, AdapterError> {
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
    fn reports_a_missing_program() {
        let err = LaunchedKernel::start("/no/such/soar", None).err().unwrap();
        assert!(err.to_string().contains("could not start"), "{err}");
    }
}
