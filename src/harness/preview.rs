//! Query preview driven by the actual harness nodes.
//!
//! The preview submits a real `FindNode` command to the source node's `Core`
//! and lets the node's ordinary responses, timers, dials, adversarial policy,
//! and secure selection run in the simulation world. It only observes the
//! resulting trace; it does not implement a second query or response policy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use crate::core::query::Query;
use crate::core::{Command, Decision, Effect, Input, RequestId, RequestKind, ResponseKind};
use crate::harness::sim::{ActorId, World, WorldError};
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

/// One of the final selected nodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    pub node: EndpointId,
    pub distance: Distance,
    /// Node whose response first returned this contact, or `None` if it was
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
    /// Secure initial shortlist from the source's routing table, before any
    /// request is sent. Includes the source when it ranks in the selection.
    pub initial: Vec<QueryResult>,
    /// Routing-table peers present when the query started.
    pub initial_known: usize,
    /// Nodes returned by the source core's secure final selection.
    pub final_nodes: Vec<QueryResult>,
    /// Every node seen during the search, ranked by ring distance.
    pub seen: Vec<QueryResult>,
    pub path: Vec<QueryStep>,
    /// Contacts actually returned by each requested node during the preview.
    pub neighbors: BTreeMap<EndpointId, Vec<EndpointId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewError {
    World(WorldError),
    Offline,
    DidNotComplete,
}

impl fmt::Display for PreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::World(error) => error.fmt(f),
            Self::Offline => f.write_str("source actor is offline"),
            Self::DidNotComplete => f.write_str("preview query did not complete"),
        }
    }
}

impl std::error::Error for PreviewError {}

impl From<WorldError> for PreviewError {
    fn from(error: WorldError) -> Self {
        Self::World(error)
    }
}

/// Run a real `Command::FindNode` against the current harness nodes and
/// collect the resulting request path and final selection from the trace.
///
/// The caller should pass an isolated world because this freezes pending
/// scripted scenario actions before submitting the preview query.
pub fn query_preview_in_world(
    world: &mut World,
    source: ActorId,
    target: Target,
) -> Result<QueryPreview, PreviewError> {
    if !world.is_online(source)? {
        return Err(PreviewError::Offline);
    }
    world.clear_scheduled_commands();

    let k = world.k();
    let alpha = world.alpha();
    let distance = |node: EndpointId| Target::from(node).distance_to(&target);
    let (source_identity, initial_routes, initial) = {
        let core = world.core(source)?;
        let source_identity = core.identity();
        let initial_routes: Vec<EndpointId> = core.routing().ids().collect();
        let mut initial_query = Query::new(source_identity, target, k, alpha);
        for node in &initial_routes {
            initial_query.add_candidate(*node);
        }
        let initial = initial_query
            .secure_closest(core.query_selection_radius())
            .into_iter()
            .map(|entry| QueryResult {
                node: entry.id,
                distance: entry.distance,
                discovered_by: None,
            })
            .collect::<Vec<_>>();
        (source_identity, initial_routes, initial)
    };
    let initial_known = initial_routes.len();

    let mut known: BTreeMap<EndpointId, Option<EndpointId>> = BTreeMap::new();
    known.insert(source_identity, None);
    for node in initial_routes {
        if node != source_identity {
            known.entry(node).or_insert(None);
        }
    }

    let at = world.now();
    world.command(source, at, Command::FindNode { target })?;

    let mut preview_query = None;
    let mut steps = Vec::new();
    let mut step_by_request = BTreeMap::new();
    let mut responses: BTreeMap<RequestId, Vec<EndpointId>> = BTreeMap::new();
    let mut neighbors: BTreeMap<EndpointId, Vec<EndpointId>> = BTreeMap::new();
    let mut round = 0usize;
    let mut completed = None;

    while let Some(record) = world.step() {
        for effect in &record.effects {
            if let Effect::SendResponse {
                request,
                kind: ResponseKind::FindNode { contacts },
                ..
            } = effect
            {
                let contacts: Vec<EndpointId> = contacts.iter().map(|contact| contact.id).collect();
                responses.insert(*request, contacts);
            }
        }

        if record.actor != source {
            continue;
        }
        if preview_query.is_none()
            && let Input::Command(Command::FindNode {
                target: command_target,
            }) = &record.input
            && *command_target == target
        {
            preview_query = record.decisions.iter().find_map(|decision| match decision {
                Decision::QueryStarted { query, .. } => Some(*query),
                _ => None,
            });
        }
        let Some(query_id) = preview_query else {
            continue;
        };

        let mut started_this_step = false;
        for decision in &record.decisions {
            match decision {
                Decision::RequestStarted {
                    request,
                    peer,
                    kind: RequestKind::FindNode { .. },
                } => {
                    if !started_this_step {
                        round += 1;
                        started_this_step = true;
                    }
                    let index = steps.len();
                    steps.push(QueryStep {
                        node: *peer,
                        distance: distance(*peer),
                        discovered_by: known.get(peer).copied().flatten(),
                        discovered: Vec::new(),
                        round,
                    });
                    step_by_request.insert(*request, index);
                }
                Decision::RequestCompleted {
                    request,
                    from,
                    kind: RequestKind::FindNode { .. },
                    ..
                } => {
                    let Some(index) = step_by_request.get(request).copied() else {
                        continue;
                    };
                    let contacts = responses.remove(request).unwrap_or_default();
                    neighbors.insert(*from, contacts.clone());
                    for contact in contacts {
                        if contact == source_identity {
                            continue;
                        }
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            known.entry(contact)
                        {
                            entry.insert(Some(*from));
                            steps[index].discovered.push(contact);
                        }
                    }
                }
                Decision::QueryCompleted { query, closest, .. } if *query == query_id => {
                    completed = Some(closest.clone());
                }
                _ => {}
            }
        }
        if completed.is_some() {
            break;
        }
    }

    let Some(completed) = completed else {
        return Err(PreviewError::DidNotComplete);
    };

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
    let final_nodes: Vec<QueryResult> = completed
        .iter()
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

    Ok(QueryPreview {
        target,
        k,
        alpha,
        rounds: round,
        initial,
        initial_known,
        final_nodes,
        seen,
        path: steps,
        neighbors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;

    use iroh_base::SecretKey;

    fn identity(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, last))
    }

    fn connect(world: &mut World, from: ActorId, to: ActorId) {
        let peer = world.peer(to).unwrap().clone();
        world
            .command(from, Duration::ZERO, Command::Connect { peer })
            .unwrap();
    }

    fn drain(world: &mut World) {
        while world.step().is_some() {}
    }

    #[test]
    fn empty_source_table_still_returns_source() {
        let mut world = World::new(Duration::from_millis(5));
        let source = world.add_node(identity(1), ip(1), Duration::from_millis(100));
        let target = Target::from(identity(2));
        let preview = query_preview_in_world(&mut world, source, target).unwrap();

        assert_eq!(preview.rounds, 0);
        assert_eq!(preview.initial_known, 0);
        assert_eq!(preview.initial, preview.final_nodes);
        assert_eq!(preview.final_nodes.len(), 1);
        assert_eq!(preview.final_nodes[0].node, identity(1));
        assert_eq!(
            preview.final_nodes[0].distance,
            Target::from(identity(1)).distance_to(&target)
        );
        assert_eq!(preview.final_nodes[0].discovered_by, None);
        assert_eq!(preview.seen.len(), 1);
        assert!(preview.path.is_empty());
    }

    #[test]
    fn requested_node_answer_comes_from_the_actual_core() {
        let mut world = World::new(Duration::from_millis(5));
        let source = world.add_node(identity(1), ip(1), Duration::from_millis(100));
        let responder = world.add_node(identity(2), ip(2), Duration::from_millis(100));
        let candidate = world.add_node(identity(3), ip(3), Duration::from_millis(100));
        connect(&mut world, source, responder);
        connect(&mut world, responder, candidate);
        drain(&mut world);

        let target = Target::from(identity(3));
        let preview = query_preview_in_world(&mut world, source, target).unwrap();

        assert_eq!(preview.initial_known, 1);
        assert!(
            preview
                .initial
                .iter()
                .any(|result| result.node == identity(2))
        );
        assert_eq!(preview.path[0].node, identity(2));
        assert_eq!(preview.path[0].discovered, vec![identity(3)]);
        assert_eq!(
            preview.neighbors.get(&identity(2)),
            Some(&vec![identity(3)])
        );
        assert!(
            preview
                .final_nodes
                .iter()
                .any(|result| result.node == identity(3))
        );
        assert_eq!(
            preview
                .seen
                .iter()
                .find(|result| result.node == identity(3))
                .unwrap()
                .discovered_by,
            Some(identity(2))
        );
    }
}
