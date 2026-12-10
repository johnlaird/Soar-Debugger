//! Kernel adapters: the only part of the core that talks to a Soar kernel.
//!
//! Views and clients never reach a kernel directly; switching from Soar 9.6
//! to Soar-Lite changes only which [`KernelAdapter`] the session holds.

use thiserror::Error;

/// How far a run request should go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunUnit {
    Phase,
    Decision,
    /// Run until stopped, halted or a breakpoint is hit.
    Forever,
}

/// Errors an adapter can report.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdapterError {
    #[error("no agent named {0}")]
    NoSuchAgent(String),
    #[error("kernel connection lost: {0}")]
    Disconnected(String),
    #[error("{0}")]
    Command(String),
}

/// Information about the connected kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelInfo {
    /// For example "Soar 9.6.3" or "Soar-Lite 0.4".
    pub name: String,
    /// Whether the adapter can restore earlier decisions (embedded Soar-Lite).
    pub supports_step_back: bool,
}

/// A connection to one Soar kernel, which may hold several agents.
pub trait KernelAdapter: Send {
    fn kernel_info(&self) -> KernelInfo;

    /// Names of the agents in the kernel.
    fn agents(&self) -> Result<Vec<String>, AdapterError>;

    /// Runs a command-line command (`print s1`, `source foo.soar`, ...) in an
    /// agent and returns its output.
    fn execute(&mut self, agent: &str, command: &str) -> Result<String, AdapterError>;

    /// Runs the agent by one unit, or until stopped. Returns the decision
    /// count afterwards.
    fn run(&mut self, agent: &str, unit: RunUnit) -> Result<u64, AdapterError>;

    /// Asks a running agent to stop at the next safe point.
    fn stop(&mut self, agent: &str) -> Result<(), AdapterError>;
}

/// An in-memory kernel for tests and for running the app without Soar.
///
/// It knows one agent, counts decisions and echoes commands.
#[derive(Debug, Default)]
pub struct FakeKernel {
    decisions: u64,
}

impl FakeKernel {
    pub const AGENT: &'static str = "soar1";

    pub fn new() -> Self {
        Self::default()
    }

    fn check(&self, agent: &str) -> Result<(), AdapterError> {
        if agent == Self::AGENT {
            Ok(())
        } else {
            Err(AdapterError::NoSuchAgent(agent.to_owned()))
        }
    }
}

impl KernelAdapter for FakeKernel {
    fn kernel_info(&self) -> KernelInfo {
        KernelInfo {
            name: "Fake kernel".to_owned(),
            supports_step_back: false,
        }
    }

    fn agents(&self) -> Result<Vec<String>, AdapterError> {
        Ok(vec![Self::AGENT.to_owned()])
    }

    fn execute(&mut self, agent: &str, command: &str) -> Result<String, AdapterError> {
        self.check(agent)?;
        let command = command.trim();
        if command.is_empty() {
            return Err(AdapterError::Command("empty command".to_owned()));
        }
        Ok(format!("fake: {command}"))
    }

    fn run(&mut self, agent: &str, unit: RunUnit) -> Result<u64, AdapterError> {
        self.check(agent)?;
        self.decisions += match unit {
            RunUnit::Phase | RunUnit::Decision => 1,
            RunUnit::Forever => 10,
        };
        Ok(self.decisions)
    }

    fn stop(&mut self, agent: &str) -> Result<(), AdapterError> {
        self.check(agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_kernel_counts_decisions() {
        let mut k = FakeKernel::new();
        assert_eq!(k.run("soar1", RunUnit::Decision), Ok(1));
        assert_eq!(k.run("soar1", RunUnit::Forever), Ok(11));
    }

    #[test]
    fn fake_kernel_rejects_unknown_agent() {
        let mut k = FakeKernel::new();
        assert_eq!(
            k.execute("nobody", "print s1"),
            Err(AdapterError::NoSuchAgent("nobody".to_owned()))
        );
    }
}
