//! Structural invariants checked against world and core snapshots.
//!
//! These checks describe facts that must hold after every transition,
//! independent of a scenario's goals. Liveness and convergence properties are
//! measurements over a run, not invariants.

use serde::{Deserialize, Serialize};

use super::sim::{ActorId, TraceRecord, World};
use crate::Target;
use crate::core::routing::RoutingChange;
use crate::core::{Core, CoreSnapshot, Decision, Effect, Input};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvariantViolation {
    pub invariant: String,
    pub actor: Option<ActorId>,
    pub trace: Option<u64>,
    pub detail: String,
}

impl InvariantViolation {
    fn new(
        invariant: &str,
        actor: Option<ActorId>,
        trace: Option<u64>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            invariant: invariant.to_string(),
            actor,
            trace,
            detail: detail.into(),
        }
    }
}

/// Check every actor and the complete trace history.
///
/// This is intended for explicit on-demand audits; the per-step hot path uses
/// [`check_step`].
pub fn check(world: &World, record: Option<&TraceRecord>) -> Vec<InvariantViolation> {
    let snapshot = world.snapshot();
    let mut violations = Vec::new();

    for actor in &snapshot.actors {
        check_core(actor.actor, &actor.core, &mut violations);
    }

    let trace = world.trace();
    for (index, item) in trace.iter().enumerate() {
        check_trace_record(world, trace, index, item, &mut violations);
    }
    if let Some(record) = record {
        check_record_effects_and_offline(world, record, &mut violations);
    }
    violations
}

/// Incrementally check the actor touched by the newest trace record.
///
/// A core transition mutates only that actor's core; effects are queued for
/// later delivery. Checking the touched core plus the new record avoids
/// cloning the whole world and scanning the full trace on every step.
pub fn check_step(world: &World, record: &TraceRecord) -> Vec<InvariantViolation> {
    let mut violations = Vec::new();
    if let Ok(core) = world.core(record.actor) {
        // Routing tables change only on routing decisions or the harness's
        // Sybil-only retention pass. Avoid re-hashing the full table on every
        // unrelated delivery in long-running simulations.
        let routing_may_change = world.actor_is_sybil(record.actor)
            || record.decisions.iter().any(|decision| {
                matches!(
                    decision,
                    Decision::Routing(
                        RoutingChange::Inserted { .. }
                            | RoutingChange::Removed { .. }
                            | RoutingChange::Replaced { .. }
                            | RoutingChange::SelfIgnored
                            | RoutingChange::BucketFull { .. }
                    )
                )
            });
        check_core_live(record.actor, core, routing_may_change, &mut violations);
    }

    if record.id == world.trace_record_count() {
        if let Some(previous_at) = record
            .id
            .checked_sub(2)
            .and_then(|index| world.trace_time_at(index as usize))
            && record.at < previous_at
        {
            violations.push(InvariantViolation::new(
                "trace-time-monotonic",
                Some(record.actor),
                Some(record.id),
                format!("time {:?} is before previous {:?}", record.at, previous_at),
            ));
        }
        if let Some(cause) = record.cause {
            if cause == 0 || cause >= record.id {
                violations.push(InvariantViolation::new(
                    "trace-cause-prior",
                    Some(record.actor),
                    Some(record.id),
                    format!("cause {cause} is not an earlier transition"),
                ));
            } else if let Some(origin_at) = world.trace_time_at(cause as usize - 1) {
                if origin_at > record.at {
                    violations.push(InvariantViolation::new(
                        "trace-cause-time",
                        Some(record.actor),
                        Some(record.id),
                        format!(
                            "cause happened at {:?} after delivery at {:?}",
                            origin_at, record.at
                        ),
                    ));
                }
            } else {
                violations.push(InvariantViolation::new(
                    "trace-cause-exists",
                    Some(record.actor),
                    Some(record.id),
                    format!("cause {cause} is missing from the trace"),
                ));
            }
        }
    } else {
        violations.push(InvariantViolation::new(
            "trace-latest-record",
            Some(record.actor),
            Some(record.id),
            "incremental check did not receive the newest trace record",
        ));
    }
    check_record_effects_and_offline(world, record, &mut violations);
    violations
}

fn check_trace_record(
    world: &World,
    trace: &[TraceRecord],
    index: usize,
    item: &TraceRecord,
    violations: &mut Vec<InvariantViolation>,
) {
    let expected_id = index as u64 + 1;
    if item.id != expected_id {
        violations.push(InvariantViolation::new(
            "trace-id-sequential",
            Some(item.actor),
            Some(item.id),
            format!("expected trace id {expected_id}"),
        ));
    }
    if let Some(previous) = index.checked_sub(1).and_then(|i| trace.get(i))
        && item.at < previous.at
    {
        violations.push(InvariantViolation::new(
            "trace-time-monotonic",
            Some(item.actor),
            Some(item.id),
            format!("time {:?} is before previous {:?}", item.at, previous.at),
        ));
    }
    if let Some(cause) = item.cause {
        if cause == 0 || cause >= item.id {
            violations.push(InvariantViolation::new(
                "trace-cause-prior",
                Some(item.actor),
                Some(item.id),
                format!("cause {cause} is not an earlier transition"),
            ));
        } else if let Some(origin) = trace.get(cause as usize - 1) {
            if origin.at > item.at {
                violations.push(InvariantViolation::new(
                    "trace-cause-time",
                    Some(item.actor),
                    Some(item.id),
                    format!(
                        "cause happened at {:?} after delivery at {:?}",
                        origin.at, item.at
                    ),
                ));
            }
        } else {
            violations.push(InvariantViolation::new(
                "trace-cause-exists",
                Some(item.actor),
                Some(item.id),
                format!("cause {cause} is missing from the trace"),
            ));
        }
    }
    let _ = world;
}

/// Check the live core without allocating a full snapshot for every
/// simulation step. Mirrors [`check_core`] against borrowed state.
fn check_core_live(
    actor: ActorId,
    core: &Core,
    check_routing: bool,
    violations: &mut Vec<InvariantViolation>,
) {
    let identity = core.identity();
    if check_routing {
        let routing = core.routing();
        if routing.local() != identity {
            violations.push(InvariantViolation::new(
                "routing-local",
                Some(actor),
                None,
                "routing table belongs to a different identity",
            ));
        }
        for (index, entries) in routing.buckets().iter().enumerate() {
            if entries.len() > routing.k() {
                violations.push(InvariantViolation::new(
                    "routing-capacity",
                    Some(actor),
                    None,
                    format!(
                        "bucket {} has {} entries, capacity {}",
                        index,
                        entries.len(),
                        routing.k()
                    ),
                ));
            }
            for entry in entries {
                if entry.id() == identity {
                    violations.push(InvariantViolation::new(
                        "routing-no-self",
                        Some(actor),
                        None,
                        "local node is present in its own routing table",
                    ));
                }
                let expected = Target::from(identity).distance_to(&Target::from(entry.id()));
                let leading = expected.leading_zeros();
                if u16::from(u8::try_from(index).unwrap_or(u8::MAX)) != leading {
                    violations.push(InvariantViolation::new(
                        "routing-bucket-index",
                        Some(actor),
                        None,
                        format!("entry belongs in bucket {}, found in {}", leading, index),
                    ));
                }
            }
        }
    }

    let alpha = core.alpha();
    if alpha == 0 {
        violations.push(InvariantViolation::new(
            "query-alpha",
            Some(actor),
            None,
            "alpha must be positive",
        ));
    }

    for (query_id, query) in core.queries() {
        let candidates = query.candidates();
        if !candidates.contains(&identity) {
            violations.push(InvariantViolation::new(
                "query-includes-source",
                Some(actor),
                None,
                "query does not rank its own source",
            ));
        }
        let requested = query.requested();
        let failed = query.failed();
        let dialing = query.dialing();
        if requested.contains(&identity) {
            violations.push(InvariantViolation::new(
                "query-never-requests-source",
                Some(actor),
                None,
                "query source appears in requested set",
            ));
        }
        if requested.iter().any(|id| failed.contains(id)) {
            violations.push(InvariantViolation::new(
                "query-states-disjoint",
                Some(actor),
                None,
                "a node is both requested and failed",
            ));
        }
        if dialing
            .iter()
            .any(|id| requested.contains(id) || failed.contains(id))
        {
            violations.push(InvariantViolation::new(
                "query-states-disjoint",
                Some(actor),
                None,
                "a dialing node is also requested or failed",
            ));
        }
        if dialing.contains(&identity) {
            violations.push(InvariantViolation::new(
                "query-never-dials-source",
                Some(actor),
                None,
                "query source is being dialed",
            ));
        }
        if !requested.is_subset(candidates)
            || !failed.is_subset(candidates)
            || !dialing.is_subset(candidates)
        {
            violations.push(InvariantViolation::new(
                "query-membership",
                Some(actor),
                None,
                "query state contains a node that is not a candidate",
            ));
        }
        let in_flight = query.in_flight();
        for request in in_flight.keys() {
            if request.get() == 0 {
                violations.push(InvariantViolation::new(
                    "request-id-nonzero",
                    Some(actor),
                    None,
                    "request id zero is not allocated",
                ));
            }
        }
        let mut in_flight_peers: Vec<_> = Vec::with_capacity(in_flight.len());
        let mut unique_peers = true;
        let mut peers_eligible = true;
        for peer in in_flight.values() {
            if in_flight_peers.contains(peer) {
                unique_peers = false;
            }
            in_flight_peers.push(*peer);
            if !candidates.contains(peer)
                || *peer == identity
                || requested.contains(peer)
                || failed.contains(peer)
                || dialing.contains(peer)
            {
                peers_eligible = false;
            }
        }
        if !unique_peers {
            violations.push(InvariantViolation::new(
                "query-in-flight-unique",
                Some(actor),
                None,
                "the same peer has more than one in-flight request in a query",
            ));
        }
        if !peers_eligible {
            violations.push(InvariantViolation::new(
                "query-in-flight-state",
                Some(actor),
                None,
                "in-flight request peer is not an eligible candidate",
            ));
        }
        if failed.contains(&identity) {
            violations.push(InvariantViolation::new(
                "query-failed-source",
                Some(actor),
                None,
                "query source appears in failed set",
            ));
        }
        if in_flight.len() + dialing.len() > alpha {
            violations.push(InvariantViolation::new(
                "query-alpha",
                Some(actor),
                None,
                format!(
                    "{} requests and {} dials exceed alpha {}",
                    in_flight.len(),
                    dialing.len(),
                    alpha
                ),
            ));
        }
        let _ = query_id;
    }

    let (no_self_session, one_session_per_peer) = core.session_invariants_fast();
    if !no_self_session {
        violations.push(InvariantViolation::new(
            "session-no-self",
            Some(actor),
            None,
            "session peer is the local node",
        ));
    }
    if !one_session_per_peer {
        violations.push(InvariantViolation::new(
            "session-one-per-peer",
            Some(actor),
            None,
            "duplicate sessions exist for one peer",
        ));
    }
}

fn check_core(actor: ActorId, core: &CoreSnapshot, violations: &mut Vec<InvariantViolation>) {
    if core.routing.local != core.identity {
        violations.push(InvariantViolation::new(
            "routing-local",
            Some(actor),
            None,
            "routing table belongs to a different identity",
        ));
    }
    let mut routed = 0u32;
    for bucket in &core.routing.buckets {
        if bucket.entries.len() > core.routing.bucket_size as usize {
            violations.push(InvariantViolation::new(
                "routing-capacity",
                Some(actor),
                None,
                format!(
                    "bucket {} has {} entries, capacity {}",
                    bucket.index,
                    bucket.entries.len(),
                    core.routing.bucket_size
                ),
            ));
        }
        for entry in &bucket.entries {
            routed += 1;
            if entry.id() == core.identity {
                violations.push(InvariantViolation::new(
                    "routing-no-self",
                    Some(actor),
                    None,
                    "local node is present in its own routing table",
                ));
            }
            let expected = Target::from(core.identity).distance_to(&Target::from(entry.id()));
            let leading = expected.leading_zeros();
            if u16::from(bucket.index) != leading {
                violations.push(InvariantViolation::new(
                    "routing-bucket-index",
                    Some(actor),
                    None,
                    format!(
                        "entry belongs in bucket {}, found in {}",
                        leading, bucket.index
                    ),
                ));
            }
        }
    }
    if routed != core.routing.node_count {
        violations.push(InvariantViolation::new(
            "routing-count",
            Some(actor),
            None,
            format!(
                "node_count is {}, found {} entries",
                core.routing.node_count, routed
            ),
        ));
    }

    if core.alpha == 0 {
        violations.push(InvariantViolation::new(
            "query-alpha",
            Some(actor),
            None,
            "alpha must be positive",
        ));
    }

    let mut query_ids = std::collections::BTreeSet::new();
    for query in &core.queries {
        if !query_ids.insert(query.query) {
            violations.push(InvariantViolation::new(
                "query-id-unique",
                Some(actor),
                None,
                format!("duplicate query id {}", query.query.get()),
            ));
        }
        let candidates: std::collections::BTreeSet<_> = query.candidates.iter().copied().collect();
        if candidates.len() != query.candidates.len() {
            violations.push(InvariantViolation::new(
                "query-candidates-unique",
                Some(actor),
                None,
                "candidate list contains duplicates",
            ));
        }
        if !candidates.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "query-includes-source",
                Some(actor),
                None,
                "query does not rank its own source",
            ));
        }
        let requested: std::collections::BTreeSet<_> = query.requested.iter().copied().collect();
        let failed: std::collections::BTreeSet<_> = query.failed.iter().copied().collect();
        let dialing: std::collections::BTreeSet<_> = query.dialing.iter().copied().collect();
        if requested.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "query-never-requests-source",
                Some(actor),
                None,
                "query source appears in requested set",
            ));
        }
        if requested.iter().any(|id| failed.contains(id)) {
            violations.push(InvariantViolation::new(
                "query-states-disjoint",
                Some(actor),
                None,
                "a node is both requested and failed",
            ));
        }
        if dialing
            .iter()
            .any(|id| requested.contains(id) || failed.contains(id))
        {
            violations.push(InvariantViolation::new(
                "query-states-disjoint",
                Some(actor),
                None,
                "a dialing node is also requested or failed",
            ));
        }
        if dialing.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "query-never-dials-source",
                Some(actor),
                None,
                "query source is being dialed",
            ));
        }
        if !requested.is_subset(&candidates)
            || !failed.is_subset(&candidates)
            || !dialing.is_subset(&candidates)
        {
            violations.push(InvariantViolation::new(
                "query-membership",
                Some(actor),
                None,
                "query state contains a node that is not a candidate",
            ));
        }
        for request in &query.in_flight {
            if request.get() == 0 {
                violations.push(InvariantViolation::new(
                    "request-id-nonzero",
                    Some(actor),
                    None,
                    "request id zero is not allocated",
                ));
            }
        }
        let in_flight_peers: std::collections::BTreeSet<_> =
            query.in_flight_peers.iter().copied().collect();
        if in_flight_peers.len() != query.in_flight_peers.len() {
            violations.push(InvariantViolation::new(
                "query-in-flight-unique",
                Some(actor),
                None,
                "the same peer has more than one in-flight request in a query",
            ));
        }
        if !in_flight_peers.is_subset(&candidates)
            || in_flight_peers.contains(&core.identity)
            || in_flight_peers
                .iter()
                .any(|id| requested.contains(id) || failed.contains(id) || dialing.contains(id))
        {
            violations.push(InvariantViolation::new(
                "query-in-flight-state",
                Some(actor),
                None,
                "in-flight request peer is not an eligible candidate",
            ));
        }
        if failed.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "query-failed-source",
                Some(actor),
                None,
                "query source appears in failed set",
            ));
        }
        if query.in_flight.len() + query.dialing.len() > core.alpha {
            violations.push(InvariantViolation::new(
                "query-alpha",
                Some(actor),
                None,
                format!(
                    "{} requests and {} dials exceed alpha {}",
                    query.in_flight.len(),
                    query.dialing.len(),
                    core.alpha
                ),
            ));
        }
    }

    let mut session_peers = std::collections::BTreeSet::new();
    for session in &core.sessions {
        if session.peer.id == core.identity {
            violations.push(InvariantViolation::new(
                "session-no-self",
                Some(actor),
                None,
                "session peer is the local node",
            ));
        }
        if !session_peers.insert(session.peer.id) {
            violations.push(InvariantViolation::new(
                "session-one-per-peer",
                Some(actor),
                None,
                "duplicate sessions exist for one peer",
            ));
        }
    }
}

fn check_record_effects_and_offline(
    world: &World,
    record: &TraceRecord,
    violations: &mut Vec<InvariantViolation>,
) {
    if let Ok(core) = world.core(record.actor) {
        for effect in &record.effects {
            match effect {
                Effect::SendRequest { to, .. } if to.id == core.identity() => {
                    violations.push(InvariantViolation::new(
                        "effect-no-self-request",
                        Some(record.actor),
                        Some(record.id),
                        "request effect addresses the local node",
                    ));
                }
                Effect::SendResponse { to, .. } if to.id == core.identity() => {
                    violations.push(InvariantViolation::new(
                        "effect-no-self-response",
                        Some(record.actor),
                        Some(record.id),
                        "response effect addresses the local node",
                    ));
                }
                Effect::Dial { peer, .. } if peer.id == core.identity() => {
                    violations.push(InvariantViolation::new(
                        "effect-no-self-dial",
                        Some(record.actor),
                        Some(record.id),
                        "dial effect addresses the local node",
                    ));
                }
                _ => {}
            }
        }
    }
    let local_timer = matches!(
        &record.input,
        Input::Observation(crate::core::Observation::TimerFired { .. })
    );
    if !local_timer && !world.is_online(record.actor).unwrap_or(false) {
        violations.push(InvariantViolation::new(
            "offline-input",
            Some(record.actor),
            Some(record.id),
            "offline actor processed a non-timer input",
        ));
    }
}
