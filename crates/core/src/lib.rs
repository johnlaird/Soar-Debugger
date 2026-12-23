//! Core of the Soar debugger.
//!
//! The core sits between Soar kernels and the debugger's clients (the
//! standalone app first; Visual Soar and other IDEs later):
//!
//! - [`adapter`]: the kernel adapter layer, and a fake kernel for tests.
//! - [`sml`]: the SML adapter, for Soar 9.6 kernels and Soar-Rust's SML
//!   server.
//! - [`embedded`]: Soar-Rust linked into the debugger, with snapshots for
//!   true stepping back (stage 6; the `soar-rust` feature, on by default).
//! - [`launch`]: starting a Soar kernel for the debugger to attach to.
//! - [`trace`]: the structured trace: typed records, folding, filters,
//!   search and export.
//! - [`protocol`]: the client protocol, which follows the Debug Adapter
//!   Protocol (DAP) message format with Content-Length framing.
//! - [`state`]: working memory with change marks, the goal stack, operator
//!   preferences and WME support.
//! - [`session`]: one client's session, which turns protocol requests into
//!   adapter calls and kernel events into protocol events.
//!
//! - [`history`]: the decision history, an on-disk event store from which
//!   earlier decisions' working memory and goal stack are rebuilt.
//! - [`breakpoints`]: conditional breakpoints, tested as the trace arrives.
//! - [`memories`]: semantic and episodic memory, RL values, chunk
//!   explanations, statistics and run summaries (stage 5).
//! - [`datamap`]: Visual Soar datamaps, checked against working memory as
//!   the agent runs, with coverage.
//! - [`checkpoint`]: an agent saved to a file, to be restored in a later
//!   run by replaying what the debugger did to it.
//! - [`startup`]: the command-line options, including the ones
//!   `Agent::SpawnDebugger` passes to the Soar Java Debugger.
//! - [`tool_link`]: how the debugger and Visual Soar reach each other.

pub mod adapter;
pub mod breakpoints;
pub mod checkpoint;
pub mod datamap;
#[cfg(feature = "soar-rust")]
pub mod embedded;
pub mod history;
pub mod launch;
pub mod memories;
pub mod protocol;
pub mod rules;
pub mod session;
pub mod sml;
pub mod startup;
pub mod state;
pub mod tool_link;
pub mod trace;

/// Version of the core, as reported to clients in `initialize`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
