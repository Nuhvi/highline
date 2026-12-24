//! Pure query preview over a snapshot of routing tables.
//!
//! This is a deterministic, I/O-free calculation used to explain an iterative
//! query from one node's point of view. It explores reachable contacts in
//! rounds of `alpha` and returns the closest `k` nodes together with the request
//! path and each request's newly discovered contacts.

use std::collections::{BTreeMap, BTreeSet};

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use crate::core::query::{Query, RequestId};
use crate::{Distance, Target};

/// One requested node and the contacts first discovered through its response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryStep {
    pub node: EndpointId,
    pub distance: Distance,
    pub discovered_by: Option<EndpointId>,
    pub discovered: Vec<EndpointId>,
    pub round: usize,
}

/// One of the final closest nodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    pub node: EndpointId,
    pub distance: Distance,
    /// Node whose request first returned this contact, or `None` if it was
    /// already present in the source's local routing table.
    pub discovered_by: Option<EndpointId>,
}

/// Deterministic result of a preview query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryPreview {
    pub target: Target,
    pub k: usize,
    pub alpha: usize,
    pub rounds: usize,
    /// The closest K nodes.
    pub final_nodes: Vec<QueryResult>,
    /// Every reachable node seen during the search, ranked by ring distance.
    pub seen: Vec<QueryResult>,
    pub path: Vec<QueryStep>,
}

/// Run an iterative query preview over immutable routing-table snapshots.
///
/// `routes` maps each node ID to the IDs in its routing table. The query
/// explores the reachable contact graph in best-first rounds of at most
/// `alpha`, then returns the closest `k` reachable nodes and the shortest
/// prefix of rounds needed to request them.
pub fn query_preview(
    source: EndpointId,
    target: Target,
    routes: &BTreeMap<EndpointId, Vec<EndpointId>>,
    k: usize,
    alpha: usize,
) -> QueryPreview {
    assert!(k > 0, "K must be positive");
    assert!(alpha > 0, "alpha must be positive");

    let distance = |node: EndpointId| Target::from(node).distance_to(&target);
    let rank = |nodes: BTreeSet<EndpointId>| {
        let mut ranked: Vec<(Distance, EndpointId)> = nodes
            .into_iter()
            .map(|node| (distance(node), node))
            .collect();
        ranked.sort_unstable_by(|left, right| {
            left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
        });
        ranked
    };

    let mut state = Query::new(source, target, k, alpha);
    let mut known: BTreeMap<EndpointId, Option<EndpointId>> = BTreeMap::new();
    known.insert(source, None);
    for node in routes.get(&source).into_iter().flatten().copied() {
        if node != source {
            state.add_candidate(node);
            known.entry(node).or_insert(None);
        }
    }

    let mut steps: Vec<QueryStep> = Vec::new();
    let mut step_index: BTreeMap<EndpointId, usize> = BTreeMap::new();
    let mut round = 0;
    let mut next_request = 0;

    while !state.is_done() {
        let mut batch = Vec::new();
        for _ in 0..alpha {
            let Some(node) = state.next_candidate() else {
                break;
            };
            next_request += 1;
            let request = RequestId::new(next_request);
            state.start_request(request, node);
            batch.push((request, node));
        }
        if batch.is_empty() {
            break;
        }
        round += 1;

        let start = steps.len();
        for (index, (_, node)) in batch.iter().copied().enumerate() {
            let step = QueryStep {
                node,
                distance: distance(node),
                discovered_by: known.get(&node).copied().flatten(),
                discovered: Vec::new(),
                round,
            };
            steps.push(step);
            step_index.insert(node, start + index);
        }

        for (request, node) in batch {
            let mut contacts: Vec<(Distance, EndpointId)> = routes
                .get(&node)
                .into_iter()
                .flatten()
                .copied()
                .filter(|contact| *contact != source && *contact != node)
                .map(|contact| (distance(contact), contact))
                .collect();
            contacts.sort_unstable_by(|left, right| {
                left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
            });
            contacts.dedup_by_key(|(_, contact)| *contact);
            let contacts: Vec<EndpointId> = contacts
                .into_iter()
                .take(k)
                .map(|(_, contact)| contact)
                .collect();
            state
                .complete_request(request, node, &contacts)
                .expect("preview request is in flight");
            let step = step_index[&node];
            for contact in contacts {
                if let std::collections::btree_map::Entry::Vacant(entry) = known.entry(contact) {
                    entry.insert(Some(node));
                    steps[step].discovered.push(contact);
                }
            }
        }
    }

    let final_nodes: Vec<QueryResult> = state
        .closest()
        .into_iter()
        .map(|entry| QueryResult {
            node: entry.id,
            distance: entry.distance,
            discovered_by: known.get(&entry.id).copied().flatten(),
        })
        .collect();
    let seen: Vec<QueryResult> = rank(known.keys().copied().collect())
        .into_iter()
        .map(|(distance, node)| QueryResult {
            node,
            distance,
            discovered_by: known.get(&node).copied().flatten(),
        })
        .collect();
    let final_ids: BTreeSet<EndpointId> = final_nodes.iter().map(|entry| entry.node).collect();

    let last_round = steps
        .iter()
        .filter(|step| final_ids.contains(&step.node))
        .map(|step| step.round)
        .max()
        .unwrap_or(0);
    let path: Vec<QueryStep> = steps
        .into_iter()
        .filter(|step| step.round <= last_round)
        .collect();

    QueryPreview {
        target,
        k,
        alpha,
        rounds: last_round,
        final_nodes,
        seen,
        path,
    }
}

/// For every node in `routes`, return the closest `limit` contacts it knows
/// by ring distance to `target`, excluding itself and `source`.
pub fn closest_neighbors(
    routes: &BTreeMap<EndpointId, Vec<EndpointId>>,
    target: Target,
    source: EndpointId,
    limit: usize,
) -> BTreeMap<EndpointId, Vec<EndpointId>> {
    let nodes: BTreeSet<EndpointId> = routes.keys().copied().collect();
    closest_neighbors_for(routes, target, source, limit, &nodes)
}

/// Closest neighbors for only the requested nodes.
pub fn closest_neighbors_for(
    routes: &BTreeMap<EndpointId, Vec<EndpointId>>,
    target: Target,
    source: EndpointId,
    limit: usize,
    nodes: &BTreeSet<EndpointId>,
) -> BTreeMap<EndpointId, Vec<EndpointId>> {
    assert!(limit > 0, "neighbor limit must be positive");
    nodes
        .iter()
        .filter_map(|node| {
            let neighbors = routes.get(node)?;
            let mut ranked: Vec<(Distance, EndpointId)> = neighbors
                .iter()
                .copied()
                .filter(|neighbor| *neighbor != *node && *neighbor != source)
                .map(|neighbor| (Target::from(neighbor).distance_to(&target), neighbor))
                .collect();
            ranked.sort_unstable_by(|left, right| {
                left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
            });
            ranked.dedup_by_key(|(_, neighbor)| *neighbor);
            Some((
                *node,
                ranked
                    .into_iter()
                    .take(limit)
                    .map(|(_, neighbor)| neighbor)
                    .collect(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn identity(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
    }

    fn node_distance(node: EndpointId, target: &Target) -> Distance {
        Target::from(node).distance_to(target)
    }

    #[test]
    fn empty_source_table_still_returns_source() {
        let source = identity(1);
        let target = Target::from(identity(2));
        let routes = BTreeMap::new();
        let preview = query_preview(source, target, &routes, 3, 2);

        assert_eq!(preview.rounds, 0);
        assert_eq!(preview.final_nodes.len(), 1);
        assert_eq!(preview.final_nodes[0].node, source);
        assert_eq!(
            preview.final_nodes[0].distance,
            node_distance(source, &target)
        );
        assert_eq!(preview.final_nodes[0].discovered_by, None);
        assert_eq!(preview.seen.len(), 1);
        assert!(preview.path.is_empty());
    }

    #[test]
    fn source_is_ranked_but_never_queried() {
        let nodes: Vec<EndpointId> = (1..=5).map(identity).collect();
        let source = nodes[0];
        let mut routes = BTreeMap::new();
        routes.insert(source, nodes[1..].to_vec());
        let target = Target::from(source);
        let preview = query_preview(source, target, &routes, 4, 2);

        assert_eq!(preview.final_nodes[0].node, source);
        assert_eq!(preview.final_nodes[0].distance.leading_zeros(), 256);
        assert!(preview.path.iter().all(|step| step.node != source));
        assert!(preview.seen.iter().any(|entry| entry.node == source));
    }

    #[test]
    fn returns_closest_k_and_rounds_in_alpha_batches() {
        let nodes: Vec<EndpointId> = (1..=8).map(identity).collect();
        let source = nodes[0];
        let mut routes = BTreeMap::new();
        routes.insert(source, nodes[1..].to_vec());
        for node in &nodes[1..] {
            let contacts = nodes
                .iter()
                .copied()
                .filter(|candidate| *candidate != source && candidate != node)
                .collect();
            routes.insert(*node, contacts);
        }
        let target = Target::from(nodes[7]);
        let preview = query_preview(source, target, &routes, 3, 2);

        let mut expected: Vec<(Distance, EndpointId)> = nodes
            .iter()
            .map(|node| (node_distance(*node, &target), *node))
            .collect();
        expected.sort_unstable_by(|left, right| {
            left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
        });
        let expected: Vec<EndpointId> =
            expected.into_iter().take(3).map(|(_, node)| node).collect();
        let actual: Vec<EndpointId> = preview.final_nodes.iter().map(|entry| entry.node).collect();

        assert_eq!(actual, expected);
        assert_eq!(preview.seen.len(), 8);
        assert_eq!(preview.final_nodes, preview.seen[..3]);
        assert_eq!(preview.k, 3);
        assert_eq!(preview.alpha, 2);
        assert!(preview.rounds > 0);
        assert!(preview.path.iter().all(|step| step.round <= preview.rounds));
        assert!(
            preview
                .path
                .windows(2)
                .all(|pair| pair[0].round <= pair[1].round)
        );
        assert!(preview.path.iter().take(2).all(|step| step.round == 1));
        let final_ids: BTreeSet<_> = actual.iter().copied().collect();
        assert!(
            preview
                .path
                .iter()
                .any(|step| final_ids.contains(&step.node))
        );
    }

    #[test]
    fn closest_neighbors_are_ranked_by_distance_and_limited() {
        let nodes: Vec<EndpointId> = (1..=6).map(identity).collect();
        let source = nodes[0];
        let target = Target::from(nodes[5]);
        let mut routes = BTreeMap::new();
        routes.insert(source, vec![nodes[1], nodes[2], nodes[3], nodes[4]]);
        routes.insert(
            nodes[1],
            vec![source, nodes[2], nodes[3], nodes[4], nodes[5]],
        );

        let neighbors = closest_neighbors(&routes, target, source, 2);
        assert_eq!(neighbors[&source].len(), 2);
        assert!(!neighbors[&nodes[1]].contains(&source));

        let mut all = nodes[1..5].to_vec();
        all.sort_by_key(|node| (node_distance(*node, &target), *node));
        assert_eq!(neighbors[&source], all[..2]);
        assert!(neighbors[&nodes[1]].len() <= 2);
    }
}
