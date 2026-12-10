//! Core of the Soar debugger.
//!
//! The core sits between Soar kernels and the debugger's clients (the
//! standalone app first; Visual Soar and other IDEs later):
//!
//! - [`adapter`]: the kernel adapter layer. Stage 1 adds the SML adapter
//!   (Soar 9.6 and Soar-Lite's SML server); stage 6 adds embedded Soar-Lite.
//! - [`protocol`]: the client protocol, which follows the Debug Adapter
//!   Protocol (DAP) message format with Content-Length framing.
//! - [`session`]: one client's session, which turns protocol requests into
//!   adapter calls.
//!
//! The event store, breakpoints and timeline arrive in later stages; see
//! `docs/design/design-proposal.md`.

pub mod adapter;
pub mod protocol;
pub mod session;

/// Version of the core, as reported to clients in `initialize`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
