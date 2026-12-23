//! Pure iterative-lookup policy shared by the protocol core and previews.
//!
//! A lookup tracks which nodes are known, which are eligible to be queried,
//! which attempts are waiting for a transport session or a response, and the
//! closest `K` reachable candidates seen so far. It performs no I/O and has no
//! clock: callers allocate query identifiers and report dial outcomes,
//! responses, and timeouts.

use std::collections::{BTreeMap, BTreeSet};

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use crate::{Distance, Target};

/// A local identifier for a lookup owned by one core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LookupId(u64);

impl LookupId {
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(crate) const fn new(value: u64) -> Self {
        Self(value)
    }
}

/// A local identifier correlating an outbound query with its response.
///
/// This is a deterministic trace handle, not a security token. A response is
/// accepted only on a confirmed session and only from the peer the query was
/// sent to; guessing another query's identifier cannot cancel or satisfy it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QueryId(u64);

impl QueryId {
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(crate) const fn new(value: u64) -> Self {
        Self(value)
    }
}

/// One of the closest reachable nodes a lookup discovered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosestNode {
    pub id: EndpointId,
    pub distance: Distance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LookupQueryError {
    NotInFlight,
    PeerMismatch,
}

/// State of one iterative lookup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lookup {
    source: EndpointId,
    target: Target,
    k: usize,
    alpha: usize,
    candidates: BTreeSet<EndpointId>,
    queried: BTreeSet<EndpointId>,
    failed: BTreeSet<EndpointId>,
    in_flight: BTreeMap<QueryId, EndpointId>,
    dialing: BTreeSet<EndpointId>,
}

impl Lookup {
    pub fn new(source: EndpointId, target: Target, k: usize, alpha: usize) -> Self {
        assert!(k > 0, "K must be positive");
        assert!(alpha > 0, "alpha must be positive");
        let mut candidates = BTreeSet::new();
        // The source is part of the ranked result when it belongs in the
        // closest K, but it is never queried.
        candidates.insert(source);
        Self {
            source,
            target,
            k,
            alpha,
            candidates,
            queried: BTreeSet::new(),
            failed: BTreeSet::new(),
            in_flight: BTreeMap::new(),
            dialing: BTreeSet::new(),
        }
    }

    pub fn source(&self) -> EndpointId {
        self.source
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn k(&self) -> usize {
        self.k
    }

    pub fn alpha(&self) -> usize {
        self.alpha
    }

    pub fn candidates(&self) -> &BTreeSet<EndpointId> {
        &self.candidates
    }

    pub fn queried(&self) -> &BTreeSet<EndpointId> {
        &self.queried
    }

    pub fn failed(&self) -> &BTreeSet<EndpointId> {
        &self.failed
    }

    pub fn in_flight(&self) -> &BTreeMap<QueryId, EndpointId> {
        &self.in_flight
    }

    pub fn dialing(&self) -> &BTreeSet<EndpointId> {
        &self.dialing
    }

    pub fn add_candidate(&mut self, node: EndpointId) {
        self.candidates.insert(node);
    }

    /// Closest reachable nodes, including the source when it ranks in the K.
    pub fn closest(&self) -> Vec<ClosestNode> {
        let mut ranked: Vec<(Distance, EndpointId)> = self
            .candidates
            .iter()
            .copied()
            .filter(|node| !self.failed.contains(node))
            .map(|node| (self.distance(node), node))
            .collect();
        sort_ranked(&mut ranked);
        ranked
            .into_iter()
            .take(self.k)
            .map(|(distance, id)| ClosestNode { id, distance })
            .collect()
    }

    /// The best non-terminal candidate in the current closest-K frontier.
    ///
    /// Failed nodes leave the frontier so a dead closest node is replaced by
    /// the next reachable one rather than ending the search early.
    pub fn next_candidate(&self) -> Option<EndpointId> {
        let mut ranked: Vec<(Distance, EndpointId)> = self
            .candidates
            .iter()
            .copied()
            .filter(|node| !self.failed.contains(node))
            .map(|node| (self.distance(node), node))
            .collect();
        sort_ranked(&mut ranked);
        ranked.into_iter().take(self.k).find_map(|(_, node)| {
            (node != self.source
                && !self.queried.contains(&node)
                && !self.dialing.contains(&node)
                && !self.in_flight.values().any(|peer| *peer == node))
            .then_some(node)
        })
    }

    /// Free query/dial slots in this lookup.
    pub fn available_slots(&self) -> usize {
        self.alpha
            .saturating_sub(self.in_flight.len() + self.dialing.len())
    }

    pub fn begin_dial(&mut self, node: EndpointId) {
        if self.candidates.contains(&node)
            && node != self.source
            && !self.queried.contains(&node)
            && !self.failed.contains(&node)
        {
            self.dialing.insert(node);
        }
    }

    pub fn dial_succeeded(&mut self, node: EndpointId) {
        self.dialing.remove(&node);
    }

    pub fn dial_failed(&mut self, node: EndpointId) {
        if self.dialing.remove(&node) {
            self.mark_failed(node);
        }
    }

    /// Mark a known candidate unusable for this lookup.
    pub fn mark_failed(&mut self, node: EndpointId) {
        if node == self.source || self.queried.contains(&node) {
            return;
        }
        self.dialing.remove(&node);
        self.failed.insert(node);
    }

    pub fn start_query(&mut self, query: QueryId, node: EndpointId) {
        debug_assert!(node != self.source);
        debug_assert!(self.candidates.contains(&node));
        debug_assert!(!self.queried.contains(&node));
        debug_assert!(!self.failed.contains(&node));
        self.dialing.remove(&node);
        self.in_flight.insert(query, node);
    }

    pub fn in_flight_peer(&self, query: QueryId) -> Option<EndpointId> {
        self.in_flight.get(&query).copied()
    }

    /// Complete an in-flight query and admit its returned contacts as hints.
    pub fn complete_query(
        &mut self,
        query: QueryId,
        from: EndpointId,
        contacts: &[EndpointId],
    ) -> Result<EndpointId, LookupQueryError> {
        let Some(expected) = self.in_flight.get(&query).copied() else {
            return Err(LookupQueryError::NotInFlight);
        };
        if expected != from {
            return Err(LookupQueryError::PeerMismatch);
        }
        self.in_flight.remove(&query);
        self.queried.insert(expected);
        for contact in contacts {
            self.candidates.insert(*contact);
        }
        Ok(expected)
    }

    /// Fail an in-flight query after its deadline and return the peer.
    pub fn timeout_query(&mut self, query: QueryId) -> Option<EndpointId> {
        let peer = self.in_flight.remove(&query)?;
        self.mark_failed(peer);
        Some(peer)
    }

    pub fn is_done(&self) -> bool {
        self.in_flight.is_empty() && self.dialing.is_empty() && self.next_candidate().is_none()
    }

    fn distance(&self, node: EndpointId) -> Distance {
        Target::from(node).distance_to(&self.target)
    }
}

fn sort_ranked(ranked: &mut [(Distance, EndpointId)]) {
    ranked.sort_unstable_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn identity(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
    }

    fn lookup(source: EndpointId, target: EndpointId) -> Lookup {
        Lookup::new(source, Target::from(target), 3, 2)
    }

    #[test]
    fn source_is_never_an_eligible_query() {
        let source = identity(1);
        let lookup = lookup(source, identity(2));
        assert_eq!(lookup.candidates(), &BTreeSet::from([source]));
        assert_eq!(lookup.next_candidate(), None);
        assert!(lookup.is_done());
        assert_eq!(lookup.closest().len(), 1);
    }

    #[test]
    fn closest_k_includes_source_and_ranks_by_distance() {
        let nodes: Vec<_> = (1..=6).map(identity).collect();
        let mut lookup = Lookup::new(nodes[0], Target::from(nodes[5]), 3, 2);
        for node in &nodes[1..] {
            lookup.add_candidate(*node);
        }
        let closest = lookup.closest();
        assert_eq!(closest.len(), 3);
        assert_eq!(closest[0].id, nodes[5]);
        assert_eq!(closest[1].id, nodes[0]);
        assert!(
            closest
                .windows(2)
                .all(|pair| pair[0].distance <= pair[1].distance)
        );
    }

    #[test]
    fn query_completion_admits_contacts_and_rejects_mismatches() {
        let source = identity(1);
        let provider = identity(2);
        let other = identity(3);
        let contact = identity(4);
        let mut lookup = lookup(source, other);
        lookup.add_candidate(provider);
        lookup.start_query(QueryId::new(1), provider);

        assert_eq!(
            lookup.complete_query(QueryId::new(1), other, &[]),
            Err(LookupQueryError::PeerMismatch)
        );
        assert_eq!(lookup.in_flight_peer(QueryId::new(1)), Some(provider));
        assert_eq!(
            lookup.complete_query(QueryId::new(1), provider, &[contact]),
            Ok(provider)
        );
        assert!(lookup.candidates().contains(&contact));
        assert!(lookup.queried().contains(&provider));
        assert_eq!(
            lookup.complete_query(QueryId::new(1), provider, &[]),
            Err(LookupQueryError::NotInFlight)
        );
    }

    #[test]
    fn failed_closest_candidate_is_replaced_in_the_frontier() {
        let source = identity(1);
        let target = identity(10);
        let near = identity(2);
        let next = identity(3);
        let mut lookup = Lookup::new(source, Target::from(target), 2, 1);
        lookup.add_candidate(near);
        lookup.add_candidate(next);
        assert_eq!(lookup.next_candidate(), Some(near));

        lookup.begin_dial(near);
        assert_eq!(lookup.available_slots(), 0);
        lookup.dial_failed(near);
        assert!(!lookup.closest().iter().any(|entry| entry.id == near));
        assert_eq!(lookup.next_candidate(), Some(next));
    }

    #[test]
    fn lookup_never_queries_beyond_the_closest_k_frontier() {
        let nodes: Vec<_> = (1..=12).map(identity).collect();
        let source = nodes[0];
        let target = Target::from(nodes[1]);
        let mut lookup = Lookup::new(source, target, 2, 4);
        for node in &nodes[1..] {
            lookup.add_candidate(*node);
        }

        let mut query = 0;
        let mut queried = 0;
        while let Some(node) = lookup.next_candidate() {
            query += 1;
            queried += 1;
            lookup.start_query(QueryId::new(query), node);
            assert_eq!(
                lookup.complete_query(QueryId::new(query), node, &[]),
                Ok(node)
            );
            assert!(queried <= 2, "lookup exceeded its K frontier");
        }
        assert!(queried <= 2);
        assert!(
            lookup
                .candidates()
                .iter()
                .any(|node| *node != source && !lookup.queried().contains(node)),
            "test needs unqueried nodes outside the frontier"
        );
        assert!(lookup.is_done());
    }

    #[test]
    fn timeout_fails_the_peer_and_frees_the_slot() {
        let source = identity(1);
        let peer = identity(2);
        let mut lookup = Lookup::new(source, Target::from(identity(3)), 1, 1);
        lookup.add_candidate(peer);
        lookup.start_query(QueryId::new(1), peer);
        assert_eq!(lookup.timeout_query(QueryId::new(1)), Some(peer));
        assert!(lookup.failed().contains(&peer));
        assert_eq!(lookup.available_slots(), 1);
        assert!(lookup.is_done());
    }
}
