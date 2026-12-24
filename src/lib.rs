pub mod core;
#[cfg(feature = "harness")]
pub mod harness;

pub use iroh_base::EndpointId;

/// Caller-supplied monotonic simulation or protocol time.
pub type Tick = u64;

pub use core::id::{Distance, Target};
pub use core::routing::{RoutingChange, RoutingEntry, RoutingSnapshot, RoutingTable};
