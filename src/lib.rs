pub mod core;
pub mod id;
pub mod invariants;
pub mod lookup;
pub mod preview;
pub mod routing;
pub mod scenario;
pub mod sim;

pub use iroh_base::EndpointId;

/// Caller-supplied monotonic simulation or protocol time.
pub type Tick = u64;

pub use id::{Distance, Target};
pub use preview::{LookupPreview, LookupResult, LookupStep, lookup_preview};
pub use routing::{RoutingChange, RoutingEntry, RoutingSnapshot, RoutingTable};
