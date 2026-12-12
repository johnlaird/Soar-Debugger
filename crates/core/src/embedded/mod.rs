//! Embedded kernels (stage 6): Soar-Rust and Soar-Rust-Lite linked into the
//! debugger, with snapshots for true stepping back.
//!
//! Both come from johnlaird/Soar-Lite-Rust: Soar-Rust-Lite is its default
//! build, Soar-Rust the build with the `soar-rust` feature (Soar-Rust-Lite plus
//! RL, working-memory activation, episodic memory, chunking and SVS). Cargo
//! links them as two crates, `soar_core` and `soar_rust_core`, and the same
//! adapter code (`kernel.rs`) is compiled once for each, in [`lite`] and
//! [`rust`].
//!
//! The kernels' agents (`cli::Agent`) are not `Send`, so they live
//! on one worker thread, which takes jobs from the adapter's methods. A run
//! occupies the worker until it ends; meanwhile `stop` works through a flag
//! the run checks at every interrupt check and decision, and the agent list
//! and decision counts are answered from copies the worker keeps current.
//!
//! **Snapshots.** The kernel is a plain value (`Kernel: Clone`) that
//! holds everything a run depends on, the random-number generator included.
//! A snapshot copies the kernel and the few command-level fields that a run
//! reads. The worker takes one when a run starts at a decision it has none
//! for (or after a command changed the agent), and every
//! [`SnapshotPolicy::every`] decisions. Restoring copies a snapshot back and
//! runs forward, silently, to the decision asked for: the agent is then
//! exactly as it was, and continuing reproduces the same run. Once there are
//! more than [`SnapshotPolicy::keep`], every other one in the older half is
//! dropped, so old decisions stay reachable at a growing replay cost.
//!
//! A restored decision `d` is the end of its cycle, after its output phase:
//! where the decision history's record of `d` ends and snapshots are taken.
//! (A run by decisions stops earlier, before the apply phase.)
//!
//! Text the agent prints during a run comes through its XML trace, as it
//! does over SML; other commands return their printed text.

/// When snapshots are taken and how many are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotPolicy {
    /// A snapshot every this many decisions.
    pub every: u64,
    /// The most snapshots kept per agent.
    pub keep: usize,
}

impl Default for SnapshotPolicy {
    fn default() -> Self {
        Self {
            every: 50,
            keep: 200,
        }
    }
}

/// Embedded Soar-Rust-Lite.
#[cfg(feature = "soar-lite")]
pub mod lite {
    use soar_core as soar;
    const PRODUCT: &str = "Soar-Rust-Lite";
    const THREAD: &str = "soar-rust-lite";
    include!("kernel.rs");
}

/// Embedded Soar-Rust.
#[cfg(feature = "soar-rust")]
pub mod rust {
    use soar_rust_core as soar;
    const PRODUCT: &str = "Soar-Rust";
    const THREAD: &str = "soar-rust";
    include!("kernel.rs");
}

#[cfg(all(test, feature = "soar-lite", feature = "soar-rust"))]
mod tests {
    /// The two dependencies stay apart: Cargo has not merged them, so only
    /// Soar-Rust has the `soar-rust` feature.
    #[test]
    fn two_builds_linked() {
        assert_eq!(soar_rust_core::PRODUCT, "Soar-Rust");
        assert_ne!(soar_core::PRODUCT, "Soar-Rust");
    }
}
