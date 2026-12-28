//! Routing table over 256-bit node IDs, stored as an ID-sorted map.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::id::Id;
use super::node::Node;

/// Maximum number of entries retained in one bucket.
pub const BUCKET_SIZE: usize = 20;
/// Number of buckets covering the 256-bit ring keyspace.
pub const BUCKET_COUNT: usize = 256;
/// Default age after which a routed node is considered stale.
pub const DEFAULT_STALE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Result of offering a confirmed node to the routing table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoutingChange {
    Inserted {
        id: Id,
        bucket: u8,
    },
    Refreshed {
        id: Id,
        bucket: u8,
        last_seen: Duration,
    },
    Removed {
        id: Id,
        bucket: u8,
    },
    SelfIgnored,
}

/// A local node's routing table stored as an ID-sorted map.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingTable {
    local: Id,
    k: usize,
    nodes: BTreeMap<Id, Node>,
}

impl RoutingTable {
    pub(crate) fn with_k(local: Id, k: usize) -> Self {
        assert!(k > 0, "K must be positive");
        Self {
            local,
            k,
            nodes: BTreeMap::new(),
        }
    }

    pub(crate) fn k(&self) -> usize {
        self.k
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn map(&self) -> &BTreeMap<Id, Node> {
        &self.nodes
    }

    pub fn get(&self, id: Id) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.nodes.keys().copied()
    }

    pub fn entries(&self) -> impl Iterator<Item = &Node> + '_ {
        self.nodes.values()
    }

    /// Index of the bucket that would hold `id`, or `None` for the local node.
    pub fn bucket_index(&self, id: Id) -> Option<usize> {
        bucket_index_for(self.local, id)
    }

    /// View nodes grouped by ring-distance bucket index.
    ///
    /// This is a read-only grouping for inspection and simulation display; the
    /// authoritative storage remains the ID-sorted map.
    pub fn buckets(&self) -> impl Iterator<Item = (u8, Vec<&Node>)> + '_ {
        let mut buckets: BTreeMap<u8, Vec<&Node>> = BTreeMap::new();
        for node in self.nodes.values() {
            if let Some(index) = self.bucket_index(node.id()) {
                let bucket = u8::try_from(index).expect("bucket index is below 256");
                buckets.entry(bucket).or_default().push(node);
            }
        }
        buckets.into_iter()
    }

    /// Indices of buckets that currently contain at least one routed node.
    pub(crate) fn non_empty_buckets(&self) -> impl Iterator<Item = u8> + '_ {
        let buckets: BTreeSet<u8> = self
            .nodes
            .keys()
            .filter_map(|id| self.bucket_index(*id))
            .map(|index| u8::try_from(index).expect("bucket index is below 256"))
            .collect();
        buckets.into_iter()
    }

    /// Offer a node that has been confirmed by an authenticated session.
    ///
    /// For now this simply inserts or refreshes the node. There is no bucket
    /// capacity check or eviction yet.
    pub fn insert(&mut self, id: Id, at: Duration) -> RoutingChange {
        let Some(index) = self.bucket_index(id) else {
            return RoutingChange::SelfIgnored;
        };
        let bucket = u8::try_from(index).expect("bucket index is below 256");
        if let Some(node) = self.nodes.get_mut(&id) {
            let last_seen = node.last_seen().max(at);
            node.set_last_seen(last_seen);
            return RoutingChange::Refreshed {
                id,
                bucket,
                last_seen,
            };
        }
        self.nodes.insert(id, Node::new(id, at));
        RoutingChange::Inserted { id, bucket }
    }

    pub fn remove(&mut self, id: Id) -> Option<Node> {
        self.nodes.remove(&id)
    }

    pub(crate) fn retain_entries(&mut self, mut keep: impl FnMut(Id) -> bool) {
        self.nodes.retain(|id, _| keep(*id));
    }

    /// Return up to `limit` routed nodes closest to `target`.
    pub fn closest(&self, target: &Id, limit: usize) -> Vec<&Node> {
        let mut nodes: Vec<(u128, &Node)> = self
            .nodes
            .values()
            .map(|node| (node.id().distance_to(target), node))
            .collect();
        nodes.sort_unstable_by(|(left_distance, left), (right_distance, right)| {
            left_distance
                .cmp(right_distance)
                .then_with(|| left.id().cmp(&right.id()))
        });
        nodes
            .into_iter()
            .take(limit)
            .map(|(_, node)| node)
            .collect()
    }
}

fn bucket_index_for(local: Id, id: Id) -> Option<usize> {
    let distance = local.ring_distance_to(&id);
    let bytes = distance.as_bytes();
    let Some(position) = bytes.iter().position(|&byte| byte != 0) else {
        return None;
    };
    let index = usize::from(position) * 8 + bytes[position].leading_zeros() as usize;
    (index < BUCKET_COUNT).then_some(index)
}
