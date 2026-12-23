pub mod core;
pub mod id;
pub mod node;
pub mod sim;

pub use iroh_base::EndpointId;

/// Caller-supplied monotonic simulation or protocol time.
pub type Tick = u64;

pub use id::{Distance, Target};
pub use node::Node;
