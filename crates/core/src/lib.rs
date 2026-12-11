//! Core of the Soar debugger.
//!
//! The core sits between Soar kernels and the debugger's clients (the
//! standalone app first; Visual Soar and other IDEs later):
//!
//! - [`adapter`]: the kernel adapter layer, and a fake kernel for tests.
//! - [`sml`]: the SML adapter, for Soar 9.6 kernels and Soar-Lite's SML
//!   server. Stage 6 adds embedded Soar-Lite.
//! - [`launch`]: starting a Soar kernel for the debugger to attach to.
//! - [`trace`]: the structured trace: typed records, folding, filters,
//!   search and export.
//! - [`protocol`]: the client protocol, which follows the Debug Adapter
//!   Protocol (DAP) message format with Content-Length framing.
//! - [`state`]: working memory with change marks, the goal stack, operator
//!   preferences, WME support and the task panel.
//! - [`session`]: one client's session, which turns protocol requests into
//!   adapter calls and kernel events into protocol events.
//!
//! The on-disk event store, breakpoints and timeline arrive in later stages;
//! see `docs/design/design-proposal.md`.

pub mod adapter;
pub mod launch;
pub mod protocol;
pub mod rules;
pub mod session;
pub mod sml;
pub mod state;
pub mod trace;

/// Version of the core, as reported to clients in `initialize`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
