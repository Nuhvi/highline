//! Static routing primitives and routing table over 256-bit node IDs.
//!
//! Routing placement depends only on endpoint IDs. Addresses and trust remain
//! in separate local state. Liveness timestamps are stored here only for
//! bucket recency and stale-entry replacement.

pub(crate) mod closest_nodes;
pub(crate) mod dht_size;
pub(crate) mod distance;
pub mod id;
mod routing_table;

pub use self::id::Id;
pub use self::routing_table::{
    BUCKET_COUNT, BUCKET_SIZE, DEFAULT_STALE_TIMEOUT, RoutingChange, RoutingEntry, RoutingTable,
};
