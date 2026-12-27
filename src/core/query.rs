//! Pure iterative-query policy shared by the protocol core and previews.
//!
//! A query tracks which nodes are known, which are eligible to be requested,
//! which attempts are waiting for a transport session or a response, and the
//! closest `K` reachable candidates seen so far. It performs no I/O and has no
//! clock: callers allocate request identifiers and report dial outcomes,
//! responses, and timeouts.

use std::collections::{BTreeMap, BTreeSet};

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use super::id::{Distance, Target};
use super::closest_nodes::select_secure;

/// A local identifier for a query owned by one core.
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

/// A local identifier correlating an outbound request with its response.
///
/// This is a deterministic trace handle, not a security token. A response is
/// accepted only on a confirmed session and only from the peer the request was
/// sent to; guessing another request's identifier cannot cancel or satisfy it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(u64);

impl RequestId {
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(crate) const fn new(value: u64) -> Self {
        Self(value)
    }
}

/// One of the closest reachable nodes a query discovered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosestNode {
    pub id: EndpointId,
    pub distance: Distance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryRequestError {
    NotInFlight,
    PeerMismatch,
}

/// State of one iterative query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    source: EndpointId,
    target: Target,
    k: usize,
    alpha: usize,
    candidates: BTreeSet<EndpointId>,
    requested: BTreeSet<EndpointId>,
    failed: BTreeSet<EndpointId>,
    in_flight: BTreeMap<RequestId, EndpointId>,
    dialing: BTreeSet<EndpointId>,
}

impl Query {
    pub fn new(source: EndpointId, target: Target, k: usize, alpha: usize) -> Self {
        assert!(k > 0, "K must be positive");
        assert!(alpha > 0, "alpha must be positive");
        let mut candidates = BTreeSet::new();
        // The source is part of the ranked result when it belongs in the
        // closest K, but it is never requested.
        candidates.insert(source);
        Self {
            source,
            target,
            k,
            alpha,
            candidates,
            requested: BTreeSet::new(),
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

    pub fn requested(&self) -> &BTreeSet<EndpointId> {
        &self.requested
    }

    pub fn failed(&self) -> &BTreeSet<EndpointId> {
        &self.failed
    }

    pub fn in_flight(&self) -> &BTreeMap<RequestId, EndpointId> {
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
        self.ranked()
            .into_iter()
            .take(self.k)
            .map(|(distance, id)| ClosestNode { id, distance })
            .collect()
    }

    /// Closest reachable nodes, expanding past a dense cluster until the
    /// estimated expected K-th distance is covered.
    pub(crate) fn secure_closest(&self, radius: Distance) -> Vec<ClosestNode> {
        select_secure(self.reachable_distances(), self.k, radius)
            .into_iter()
            .map(|(distance, id)| ClosestNode { id, distance })
            .collect()
    }

    /// The best non-terminal candidate in the current closest-K frontier.
    ///
    /// Failed nodes leave the frontier so a dead closest node is replaced by
    /// the next reachable one rather than ending the search early.
    pub fn next_candidate(&self) -> Option<EndpointId> {
        self.next_candidate_in(&self.ranked().into_iter().take(self.k).collect::<Vec<_>>())
    }

    pub(crate) fn secure_next_candidate(&self, radius: Distance) -> Option<EndpointId> {
        self.next_candidate_in(&select_secure(
            self.reachable_distances(),
            self.k,
            radius,
        ))
    }

    fn next_candidate_in(&self, ranked: &[(Distance, EndpointId)]) -> Option<EndpointId> {
        ranked.iter().copied().find_map(|(_, node)| {
            (node != self.source
                && !self.requested.contains(&node)
                && !self.dialing.contains(&node)
                && !self.in_flight.values().any(|peer| *peer == node))
            .then_some(node)
        })
    }

    fn reachable_candidates(&self) -> impl Iterator<Item = EndpointId> + '_ {
        self.candidates
            .iter()
            .copied()
            .filter(|node| !self.failed.contains(node))
    }

    fn reachable_distances(&self) -> impl Iterator<Item = (Distance, EndpointId)> + '_ {
        self.reachable_candidates()
            .map(|node| (self.distance(node), node))
    }

    fn ranked(&self) -> Vec<(Distance, EndpointId)> {
        let mut ranked: Vec<(Distance, EndpointId)> = self.reachable_distances().collect();
        sort_ranked(&mut ranked);
        ranked
    }

    /// Free request/dial slots in this query.
    pub fn available_slots(&self) -> usize {
        self.alpha
            .saturating_sub(self.in_flight.len() + self.dialing.len())
    }

    pub fn begin_dial(&mut self, node: EndpointId) {
        if self.candidates.contains(&node)
            && node != self.source
            && !self.requested.contains(&node)
            && !self.failed.contains(&node)
            && !self.dialing.contains(&node)
            && !self.in_flight.values().any(|peer| *peer == node)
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

    /// Mark a known candidate unusable for this query.
    pub fn mark_failed(&mut self, node: EndpointId) {
        if node == self.source || self.requested.contains(&node) {
            return;
        }
        self.dialing.remove(&node);
        self.failed.insert(node);
    }

    pub fn start_request(&mut self, request: RequestId, node: EndpointId) {
        assert!(node != self.source, "query source is never requested");
        assert!(
            self.candidates.contains(&node),
            "request node is not a candidate"
        );
        assert!(
            !self.requested.contains(&node),
            "node was already requested"
        );
        assert!(!self.failed.contains(&node), "node already failed");
        assert!(
            !self.in_flight.values().any(|peer| *peer == node),
            "node already has an in-flight request"
        );
        assert!(
            !self.in_flight.contains_key(&request),
            "request id is already in flight"
        );
        self.dialing.remove(&node);
        self.in_flight.insert(request, node);
    }

    pub fn in_flight_peer(&self, request: RequestId) -> Option<EndpointId> {
        self.in_flight.get(&request).copied()
    }

    /// Complete an in-flight request and admit its returned contacts as hints.
    pub fn complete_request(
        &mut self,
        request: RequestId,
        from: EndpointId,
        contacts: &[EndpointId],
    ) -> Result<EndpointId, QueryRequestError> {
        let Some(expected) = self.in_flight.get(&request).copied() else {
            return Err(QueryRequestError::NotInFlight);
        };
        if expected != from {
            return Err(QueryRequestError::PeerMismatch);
        }
        self.in_flight.remove(&request);
        self.requested.insert(expected);
        for contact in contacts {
            self.candidates.insert(*contact);
        }
        Ok(expected)
    }

    /// Fail an in-flight request after its deadline and return the peer.
    pub fn timeout_request(&mut self, request: RequestId) -> Option<EndpointId> {
        let peer = self.in_flight.remove(&request)?;
        self.mark_failed(peer);
        Some(peer)
    }

    pub fn is_done(&self) -> bool {
        self.in_flight.is_empty() && self.dialing.is_empty() && self.next_candidate().is_none()
    }

    pub(crate) fn is_done_secure(&self, radius: Distance) -> bool {
        self.in_flight.is_empty()
            && self.dialing.is_empty()
            && self.secure_next_candidate(radius).is_none()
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

    fn query(source: EndpointId, target: EndpointId) -> Query {
        Query::new(source, Target::from(target), 3, 2)
    }

    #[test]
    fn source_is_never_an_eligible_request() {
        let source = identity(1);
        let query = query(source, identity(2));
        assert_eq!(query.candidates(), &BTreeSet::from([source]));
        assert_eq!(query.next_candidate(), None);
        assert!(query.is_done());
        assert_eq!(query.closest().len(), 1);
    }

    #[test]
    fn closest_k_includes_source_and_ranks_by_distance() {
        let nodes: Vec<_> = (1..=6).map(identity).collect();
        let mut query = Query::new(nodes[0], Target::from(nodes[5]), 3, 2);
        for node in &nodes[1..] {
            query.add_candidate(*node);
        }
        let closest = query.closest();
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
    fn request_completion_admits_contacts_and_rejects_mismatches() {
        let source = identity(1);
        let provider = identity(2);
        let other = identity(3);
        let contact = identity(4);
        let mut query = query(source, other);
        query.add_candidate(provider);
        query.start_request(RequestId::new(1), provider);

        assert_eq!(
            query.complete_request(RequestId::new(1), other, &[]),
            Err(QueryRequestError::PeerMismatch)
        );
        assert_eq!(query.in_flight_peer(RequestId::new(1)), Some(provider));
        assert_eq!(
            query.complete_request(RequestId::new(1), provider, &[contact]),
            Ok(provider)
        );
        assert!(query.candidates().contains(&contact));
        assert!(query.requested().contains(&provider));
        assert_eq!(
            query.complete_request(RequestId::new(1), provider, &[]),
            Err(QueryRequestError::NotInFlight)
        );
    }

    #[test]
    fn failed_closest_candidate_is_replaced_in_the_frontier() {
        let source = identity(1);
        let target = identity(10);
        let near = identity(2);
        let next = identity(3);
        let mut query = Query::new(source, Target::from(target), 2, 1);
        query.add_candidate(near);
        query.add_candidate(next);
        assert_eq!(query.next_candidate(), Some(near));

        query.begin_dial(near);
        assert_eq!(query.available_slots(), 0);
        query.dial_failed(near);
        assert!(!query.closest().iter().any(|entry| entry.id == near));
        assert_eq!(query.next_candidate(), Some(next));
    }

    #[test]
    fn query_never_requests_beyond_the_closest_k_frontier() {
        let nodes: Vec<_> = (1..=12).map(identity).collect();
        let source = nodes[0];
        let target = Target::from(nodes[1]);
        let mut query = Query::new(source, target, 2, 4);
        for node in &nodes[1..] {
            query.add_candidate(*node);
        }

        let mut request = 0;
        let mut requested = 0;
        while let Some(node) = query.next_candidate() {
            request += 1;
            requested += 1;
            query.start_request(RequestId::new(request), node);
            assert_eq!(
                query.complete_request(RequestId::new(request), node, &[]),
                Ok(node)
            );
            assert!(requested <= 2, "query exceeded its K frontier");
        }
        assert!(requested <= 2);
        assert!(
            query
                .candidates()
                .iter()
                .any(|node| *node != source && !query.requested().contains(node)),
            "test needs unrequested nodes outside the frontier"
        );
        assert!(query.is_done());
    }

    #[test]
    fn timeout_fails_the_peer_and_frees_the_slot() {
        let source = identity(1);
        let peer = identity(2);
        let mut query = Query::new(source, Target::from(identity(3)), 1, 1);
        query.add_candidate(peer);
        query.start_request(RequestId::new(1), peer);
        assert_eq!(query.timeout_request(RequestId::new(1)), Some(peer));
        assert!(query.failed().contains(&peer));
        assert_eq!(query.available_slots(), 1);
        assert!(query.is_done());
    }
}
