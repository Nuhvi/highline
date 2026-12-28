//! Routing table over 256-bit node IDs on the numeric ID ring.
//!
//! Routing placement depends only on endpoint IDs. Addresses and trust remain
//! in separate local state. Liveness timestamps are stored here only for
//! bucket recency and stale-entry replacement.

use serde::{Deserialize, Serialize};

use std::time::Duration;

use super::distance::ring_distance;
use super::id::Id;

/// Maximum number of entries retained in one bucket.
pub const BUCKET_SIZE: usize = 20;
/// Number of buckets covering the 256-bit ring keyspace.
pub const BUCKET_COUNT: usize = 256;
/// Default age after which a routed node is considered stale.
pub const DEFAULT_STALE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// One routed node and when this table last confirmed direct contact with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingEntry {
    id: Id,
    last_seen: Duration,
}

impl RoutingEntry {
    pub fn id(&self) -> Id {
        self.id
    }

    pub fn last_seen(&self) -> Duration {
        self.last_seen
    }
}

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
    Replaced {
        id: Id,
        bucket: u8,
        evicted: Id,
    },
    SelfIgnored,
    BucketFull {
        id: Id,
        bucket: u8,
    },
}

/// Point-in-time routing table view for trace inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingSnapshot {
    pub local: Id,
    pub bucket_size: u32,
    pub node_count: u32,
    pub buckets: Vec<BucketSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketSnapshot {
    pub index: u8,
    pub entries: Vec<RoutingEntry>,
}

/// A local node's routing table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingTable {
    local: Id,
    k: usize,
    buckets: Vec<Vec<RoutingEntry>>,
}

impl RoutingTable {
    pub fn new(local: Id) -> Self {
        Self::with_k(local, BUCKET_SIZE)
    }

    pub(crate) fn with_k(local: Id, k: usize) -> Self {
        assert!(k > 0, "K must be positive");
        Self {
            local,
            k,
            buckets: vec![Vec::new(); BUCKET_COUNT],
        }
    }

    pub(crate) fn k(&self) -> usize {
        self.k
    }

    pub(crate) fn buckets(&self) -> &[Vec<RoutingEntry>] {
        &self.buckets
    }

    pub fn local(&self) -> Id {
        self.local
    }

    pub fn len(&self) -> usize {
        self.buckets.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.iter().all(Vec::is_empty)
    }

    pub fn get(&self, id: Id) -> Option<&RoutingEntry> {
        let bucket = self.bucket_index(id)?;
        self.buckets[bucket].iter().find(|entry| entry.id == id)
    }

    /// Iterate over routed nodes without allocating a snapshot.
    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.buckets
            .iter()
            .flat_map(|entries| entries.iter().map(|entry| entry.id))
    }

    /// Iterate over routing entries in bucket order and least-recently-seen order.
    pub fn entries(&self) -> impl Iterator<Item = &RoutingEntry> + '_ {
        self.buckets.iter().flat_map(|entries| entries.iter())
    }

    /// Indices of buckets that currently contain at least one routed node.
    pub(crate) fn non_empty_buckets(&self) -> impl Iterator<Item = u8> + '_ {
        self.buckets
            .iter()
            .enumerate()
            .filter(|(_, entries)| !entries.is_empty())
            .map(|(index, _)| u8::try_from(index).expect("bucket index is below 256"))
    }

    /// Index of the bucket that would hold `id`, or `None` for the local node.
    pub fn bucket_index(&self, id: Id) -> Option<usize> {
        let distance = ring_distance(&self.local, &id);
        let bytes = distance.as_bytes();
        let Some(position) = bytes.iter().position(|&byte| byte != 0) else {
            return None;
        };
        let index = usize::from(position) * 8 + bytes[position].leading_zeros() as usize;
        (index < BUCKET_COUNT).then_some(index)
    }

    /// Offer a node that has been confirmed by an authenticated session.
    ///
    /// An existing node refreshes its timestamp and moves to the most-recent
    /// end of its bucket. A full bucket rejects the newcomer; the caller is
    /// responsible for probing the least-recently-seen entry and only replacing
    /// it after a confirmed liveness failure.
    pub fn insert(&mut self, id: Id, at: Duration) -> RoutingChange {
        let Some(index) = self.bucket_index(id) else {
            return RoutingChange::SelfIgnored;
        };
        let bucket = u8::try_from(index).expect("bucket index is below 256");
        let entries = &mut self.buckets[index];

        if let Some(position) = entries.iter().position(|entry| entry.id == id) {
            let last_seen = entries[position].last_seen.max(at);
            entries[position].last_seen = last_seen;
            if position + 1 != entries.len() {
                let entry = entries.remove(position);
                entries.push(entry);
            }
            return RoutingChange::Refreshed {
                id,
                bucket,
                last_seen,
            };
        }

        if entries.len() >= self.k {
            return RoutingChange::BucketFull { id, bucket };
        }

        entries.push(RoutingEntry { id, last_seen: at });
        RoutingChange::Inserted { id, bucket }
    }

    /// Return the least-recently-seen entry in `bucket`, if any.
    pub(crate) fn oldest_in_bucket(&self, bucket: usize) -> Option<Id> {
        self.buckets.get(bucket)?.first().map(|entry| entry.id)
    }

    /// Atomically replace `evicted` with a confirmed `incoming` node in the
    /// same bucket.
    pub(crate) fn replace(
        &mut self,
        evicted: Id,
        incoming: Id,
        at: Duration,
    ) -> Option<RoutingChange> {
        let index = self.bucket_index(incoming)?;
        if self.bucket_index(evicted)? != index {
            return None;
        }
        let bucket = u8::try_from(index).expect("bucket index is below 256");
        let entries = &mut self.buckets[index];
        if entries.iter().any(|entry| entry.id == incoming) {
            return None;
        }
        let evicted_position = entries.iter().position(|entry| entry.id == evicted)?;
        entries.remove(evicted_position);
        entries.push(RoutingEntry {
            id: incoming,
            last_seen: at,
        });
        Some(RoutingChange::Replaced {
            id: incoming,
            bucket,
            evicted,
        })
    }

    pub(crate) fn retain_entries(&mut self, mut keep: impl FnMut(Id) -> bool) {
        for bucket in &mut self.buckets {
            bucket.retain(|entry| keep(entry.id));
        }
    }

    pub fn remove(&mut self, id: Id) -> Option<RoutingEntry> {
        let bucket = self.bucket_index(id)?;
        let entries = &mut self.buckets[bucket];
        let index = entries.iter().position(|entry| entry.id == id)?;
        Some(entries.remove(index))
    }

    /// Return up to `limit` routed nodes closest to `target`.
    ///
    /// Distinct IDs can be equidistant on the ring, so node ID is used as a
    /// stable final ordering key.
    pub fn closest(&self, target: &Id, limit: usize) -> Vec<&RoutingEntry> {
        let mut entries: Vec<(u128, &RoutingEntry)> = self
            .buckets
            .iter()
            .flat_map(|bucket| bucket.iter())
            .map(|entry| (Id::from(entry.id).distance_to(target), entry))
            .collect();
        entries.sort_unstable_by(|(left_distance, left), (right_distance, right)| {
            left_distance
                .cmp(right_distance)
                .then_with(|| left.id.cmp(&right.id))
        });
        entries
            .into_iter()
            .take(limit)
            .map(|(_, entry)| entry)
            .collect()
    }

    pub fn snapshot(&self) -> RoutingSnapshot {
        RoutingSnapshot {
            local: self.local,
            bucket_size: self.k as u32,
            node_count: self.len() as u32,
            buckets: self
                .buckets
                .iter()
                .enumerate()
                .filter(|(_, entries)| !entries.is_empty())
                .map(|(index, entries)| BucketSnapshot {
                    index: u8::try_from(index).expect("bucket index is below 256"),
                    entries: entries.clone(),
                })
                .collect(),
        }
    }
}

impl RoutingSnapshot {
    /// Index of the bucket that would hold `id` relative to this snapshot's
    /// local node, or `None` for the local node itself.
    pub(crate) fn bucket_index(&self, id: Id) -> Option<usize> {
        let distance = ring_distance(&self.local, &id);
        let bytes = distance.as_bytes();
        let Some(position) = bytes.iter().position(|&byte| byte != 0) else {
            return None;
        };
        let index = usize::from(position) * 8 + bytes[position].leading_zeros() as usize;
        (index < BUCKET_COUNT).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn identity(seed: u64) -> Id {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&seed.to_le_bytes());
        SecretKey::from_bytes(&bytes).public().into()
    }

    fn same_bucket(table: &RoutingTable, count: usize) -> (u8, Vec<Id>) {
        let mut by_bucket: std::collections::BTreeMap<u8, Vec<Id>> = Default::default();
        let mut seed = 1u64;
        loop {
            let candidate = identity(seed);
            seed += 1;
            let Some(index) = table.bucket_index(candidate) else {
                continue;
            };
            let bucket = u8::try_from(index).expect("bucket index is below 256");
            let entries = by_bucket.entry(bucket).or_default();
            if !entries.contains(&candidate) {
                entries.push(candidate);
            }
            if entries.len() == count {
                return (bucket, entries.clone());
            }
        }
    }

    #[test]
    fn self_entry_is_ignored() {
        let local = identity(0);
        let mut table = RoutingTable::new(local);

        assert_eq!(table.insert(local, ms(10)), RoutingChange::SelfIgnored);
        assert!(table.is_empty());
        assert_eq!(table.bucket_index(local), None);
    }

    #[test]
    fn insertion_refresh_and_removal_are_by_endpoint_id() {
        let mut table = RoutingTable::new(identity(0));
        let remote = identity(1);
        let bucket = table.bucket_index(remote).unwrap() as u8;

        assert_eq!(
            table.insert(remote, ms(10)),
            RoutingChange::Inserted { id: remote, bucket }
        );
        assert_eq!(table.len(), 1);
        assert_eq!(table.get(remote).unwrap().last_seen(), ms(10));

        assert_eq!(
            table.insert(remote, ms(15)),
            RoutingChange::Refreshed {
                id: remote,
                bucket,
                last_seen: ms(15)
            }
        );
        assert_eq!(table.len(), 1);
        assert_eq!(table.get(remote).unwrap().last_seen(), ms(15));

        // Time entering the table is monotonic per entry.
        assert_eq!(
            table.insert(remote, ms(12)),
            RoutingChange::Refreshed {
                id: remote,
                bucket,
                last_seen: ms(15)
            }
        );
        assert_eq!(table.get(remote).unwrap().last_seen(), ms(15));

        assert_eq!(table.remove(remote).unwrap().id(), remote);
        assert!(table.is_empty());
    }

    #[test]
    fn buckets_hold_twenty_entries_then_reject() {
        let local = identity(0);
        let mut table = RoutingTable::new(local);
        let (bucket, same_bucket) = same_bucket(&table, BUCKET_SIZE + 1);

        for (index, candidate) in same_bucket[..BUCKET_SIZE].iter().enumerate() {
            assert_eq!(
                table.insert(*candidate, ms(index as u64)),
                RoutingChange::Inserted {
                    id: *candidate,
                    bucket
                }
            );
        }
        assert_eq!(table.len(), BUCKET_SIZE);

        assert_eq!(
            table.insert(same_bucket[BUCKET_SIZE], ms(100)),
            RoutingChange::BucketFull {
                id: same_bucket[BUCKET_SIZE],
                bucket
            }
        );
        assert_eq!(table.len(), BUCKET_SIZE);
    }

    #[test]
    fn custom_k_controls_bucket_capacity() {
        let local = identity(0);
        let mut table = RoutingTable::with_k(local, 3);
        let (bucket, same_bucket) = same_bucket(&table, 4);

        for (index, candidate) in same_bucket[..3].iter().enumerate() {
            assert!(matches!(
                table.insert(*candidate, ms(index as u64)),
                RoutingChange::Inserted { bucket: inserted, .. } if inserted == bucket
            ));
        }
        assert_eq!(
            table.insert(same_bucket[3], ms(10)),
            RoutingChange::BucketFull {
                id: same_bucket[3],
                bucket
            }
        );
        assert_eq!(table.snapshot().bucket_size, 3);
    }

    #[test]
    fn closest_returns_nodes_in_ring_distance_order() {
        let mut table = RoutingTable::new(identity(0));
        for seed in 1..=10 {
            table.insert(identity(seed), ms(0));
        }
        let target = Id::from_bytes([0x5a; 32]);

        let closest = table.closest(&target, 4);
        assert_eq!(closest.len(), 4);
        let distances: Vec<_> = closest
            .iter()
            .map(|entry| Id::from(entry.id()).distance_to(&target))
            .collect();
        assert!(distances.windows(2).all(|pair| pair[0] < pair[1]));

        let all = table.closest(&target, usize::MAX);
        assert_eq!(all.len(), table.len());
        assert_eq!(table.closest(&target, 0).len(), 0);
    }

    #[test]
    fn snapshot_contains_only_nonempty_buckets() {
        let mut table = RoutingTable::new(identity(0));
        let remote = identity(1);
        let bucket = table.bucket_index(remote).unwrap() as u8;
        table.insert(remote, ms(7));

        let snapshot = table.snapshot();
        assert_eq!(snapshot.local, table.local());
        assert_eq!(snapshot.node_count, 1);
        assert_eq!(snapshot.buckets.len(), 1);
        assert_eq!(snapshot.buckets[0].index, bucket);
        assert_eq!(snapshot.buckets[0].entries[0].id(), remote);
    }
}
