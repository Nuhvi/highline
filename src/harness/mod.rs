//! Feature-gated simulation, measurement, preview, and invariant harness.
//!
//! Enable the `harness` Cargo feature for deterministic simulations, the web
//! visualization example, scenario sweeps, and trace validation. Production
//! builds only compile the protocol [`crate::core`] module.

pub mod attack;
pub mod invariants;
pub mod preview;
pub mod scenario;
pub mod sim;
