//! Structural invariants checked against world and core snapshots.
//!
//! These checks describe facts that must hold after every transition,
//! independent of a scenario's goals. Liveness and convergence properties are
//! measurements over a run, not invariants.

use serde::{Deserialize, Serialize};

use crate::Target;
use crate::core::{CoreSnapshot, Effect, Input};
use crate::sim::{ActorId, TraceRecord, World};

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
        check_core(record.actor, &core.snapshot(), &mut violations);
    }

    let trace = world.trace();
    if record.id as usize == trace.len() {
        let index = trace.len() - 1;
        check_trace_record(world, trace, index, record, &mut violations);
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
            format!("time {} is before previous {}", item.at, previous.at),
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
                        "cause happened at {} after delivery at {}",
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
            "lookup-alpha",
            Some(actor),
            None,
            "alpha must be positive",
        ));
    }

    let mut lookup_ids = std::collections::BTreeSet::new();
    for lookup in &core.lookups {
        if !lookup_ids.insert(lookup.lookup) {
            violations.push(InvariantViolation::new(
                "lookup-id-unique",
                Some(actor),
                None,
                format!("duplicate lookup id {}", lookup.lookup.get()),
            ));
        }
        let candidates: std::collections::BTreeSet<_> = lookup.candidates.iter().copied().collect();
        if candidates.len() != lookup.candidates.len() {
            violations.push(InvariantViolation::new(
                "lookup-candidates-unique",
                Some(actor),
                None,
                "candidate list contains duplicates",
            ));
        }
        if !candidates.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "lookup-includes-source",
                Some(actor),
                None,
                "lookup does not rank its own source",
            ));
        }
        let queried: std::collections::BTreeSet<_> = lookup.queried.iter().copied().collect();
        let failed: std::collections::BTreeSet<_> = lookup.failed.iter().copied().collect();
        let dialing: std::collections::BTreeSet<_> = lookup.dialing.iter().copied().collect();
        if queried.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "lookup-never-queries-source",
                Some(actor),
                None,
                "lookup source appears in queried set",
            ));
        }
        if queried.iter().any(|id| failed.contains(id)) {
            violations.push(InvariantViolation::new(
                "lookup-states-disjoint",
                Some(actor),
                None,
                "a node is both queried and failed",
            ));
        }
        if dialing
            .iter()
            .any(|id| queried.contains(id) || failed.contains(id))
        {
            violations.push(InvariantViolation::new(
                "lookup-states-disjoint",
                Some(actor),
                None,
                "a dialing node is also queried or failed",
            ));
        }
        if dialing.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "lookup-never-dials-source",
                Some(actor),
                None,
                "lookup source is being dialed",
            ));
        }
        if !queried.is_subset(&candidates)
            || !failed.is_subset(&candidates)
            || !dialing.is_subset(&candidates)
        {
            violations.push(InvariantViolation::new(
                "lookup-membership",
                Some(actor),
                None,
                "lookup state contains a node that is not a candidate",
            ));
        }
        for query in &lookup.in_flight {
            if query.get() == 0 {
                violations.push(InvariantViolation::new(
                    "query-id-nonzero",
                    Some(actor),
                    None,
                    "query id zero is not allocated",
                ));
            }
        }
        let in_flight_peers: std::collections::BTreeSet<_> =
            lookup.in_flight_peers.iter().copied().collect();
        if in_flight_peers.len() != lookup.in_flight_peers.len() {
            violations.push(InvariantViolation::new(
                "lookup-in-flight-unique",
                Some(actor),
                None,
                "the same peer has more than one in-flight query in a lookup",
            ));
        }
        if !in_flight_peers.is_subset(&candidates)
            || in_flight_peers.contains(&core.identity)
            || in_flight_peers
                .iter()
                .any(|id| queried.contains(id) || failed.contains(id) || dialing.contains(id))
        {
            violations.push(InvariantViolation::new(
                "lookup-in-flight-state",
                Some(actor),
                None,
                "in-flight query peer is not an eligible candidate",
            ));
        }
        if failed.contains(&core.identity) {
            violations.push(InvariantViolation::new(
                "lookup-failed-source",
                Some(actor),
                None,
                "lookup source appears in failed set",
            ));
        }
        if lookup.in_flight.len() + lookup.dialing.len() > core.alpha {
            violations.push(InvariantViolation::new(
                "lookup-alpha",
                Some(actor),
                None,
                format!(
                    "{} queries and {} dials exceed alpha {}",
                    lookup.in_flight.len(),
                    lookup.dialing.len(),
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
                Effect::SendQuery { to, .. } | Effect::SendQueryResponse { to, .. } => {
                    if to.id == core.identity() {
                        violations.push(InvariantViolation::new(
                            "effect-no-self-query",
                            Some(record.actor),
                            Some(record.id),
                            "query effect addresses the local node",
                        ));
                    }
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
