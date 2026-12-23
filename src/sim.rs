//! Discrete-event simulation harness for deterministic Highline cores.
//!
//! The simulator owns the clock, event ordering, transport behavior, and
//! tracing. Cores only see ordinary [`Input`] values and cannot inspect the
//! world or other cores. Every delivered effect has an explicit causal link to
//! the trace record that produced it.
//!
//! This is a harness for experiments, not a second protocol implementation.
//! As the real transport and protocol layers grow, this module should model
//! only the environment those layers need.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;
use std::net::IpAddr;

use iroh_base::{EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};

use crate::Tick;
use crate::core::{
    self, Command, Core, CoreSnapshot, DEFAULT_ALPHA, DialId, Effect, Input, Observation, TimerId,
};
use crate::routing::BUCKET_SIZE;

/// Derive a simulated node identity from a deterministic 32-byte seed.
///
/// This is offline Ed25519 key generation: no transport endpoint is bound and
/// no connection is made. It exists for reproducible simulations and is not a
/// source of production keys.
pub fn identity_from_seed(seed: [u8; 32]) -> EndpointId {
    SecretKey::from_bytes(&seed).public()
}

/// Stable identifier for an actor in one simulation world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActorId(u64);

impl ActorId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// One delivered event and its resulting transition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceRecord {
    /// Monotonic trace identifier, starting at one.
    pub id: u64,
    /// Trace record whose effect caused this event, if any.
    pub cause: Option<u64>,
    pub at: Tick,
    pub actor: ActorId,
    /// Revision of the actor's core after this transition.
    pub revision: u64,
    pub input: Input,
    pub effects: Vec<Effect>,
    pub decisions: Vec<core::Decision>,
}

/// Serializable state of every actor at a point in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub now: Tick,
    pub pending_events: usize,
    pub actors: Vec<ActorSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorSnapshot {
    pub actor: ActorId,
    pub address: IpAddr,
    pub core: CoreSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldError {
    UnknownActor(ActorId),
}

impl fmt::Display for WorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownActor(actor) => write!(f, "unknown simulation actor {}", actor.get()),
        }
    }
}

impl std::error::Error for WorldError {}

#[derive(Clone, Debug)]
struct SimActor {
    address: IpAddr,
    peer: EndpointAddr,
    core: Core,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CancelKey {
    Dial { source: ActorId, dial: DialId },
    Timer { actor: ActorId, timer: TimerId },
}

#[derive(Clone, Debug)]
struct Queued {
    at: Tick,
    seq: u64,
    actor: ActorId,
    input: Input,
    cause: Option<u64>,
    cancel: Option<CancelKey>,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.seq == other.seq
    }
}

impl Eq for Queued {}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap; reverse so the smallest (at, seq) wins.
        other
            .at
            .cmp(&self.at)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// A discrete-event simulation of several cores.
#[derive(Clone)]
pub struct World {
    latency: Tick,
    k: usize,
    alpha: usize,
    now: Tick,
    actors: BTreeMap<ActorId, SimActor>,
    events: BinaryHeap<Queued>,
    cancelled: BTreeSet<CancelKey>,
    next_actor: u64,
    next_event: u64,
    next_trace: u64,
    trace: Vec<TraceRecord>,
}

impl World {
    /// Create an empty world with the default K and per-delivery latency.
    pub fn new(latency: Tick) -> Self {
        Self::with_params(latency, BUCKET_SIZE, DEFAULT_ALPHA)
    }

    /// Create an empty world with a simulation-wide K and the default alpha.
    pub fn with_k(latency: Tick, k: usize) -> Self {
        Self::with_params(latency, k, DEFAULT_ALPHA)
    }

    /// Create an empty world with one simulation-wide K and lookup alpha.
    ///
    /// Both values are applied uniformly to every core. K controls bucket
    /// capacity and the final closest set; alpha controls how many lookups may
    /// be active at once. Nodes do not configure them independently.
    pub fn with_params(latency: Tick, k: usize, alpha: usize) -> Self {
        assert!(k > 0, "K must be positive");
        assert!(alpha > 0, "alpha must be positive");
        Self {
            latency,
            k,
            alpha,
            now: 0,
            actors: BTreeMap::new(),
            events: BinaryHeap::new(),
            cancelled: BTreeSet::new(),
            next_actor: 1,
            next_event: 1,
            next_trace: 1,
            trace: Vec::new(),
        }
    }

    /// Add a node with its own core and endpoint ID.
    ///
    /// Simulated contacts use an [`EndpointAddr`] containing only the endpoint
    /// ID. Network location remains separate world metadata.
    pub fn add_node(
        &mut self,
        identity: EndpointId,
        address: IpAddr,
        connect_timeout: Tick,
    ) -> ActorId {
        let actor = ActorId(self.next_actor);
        self.next_actor += 1;
        self.actors.insert(
            actor,
            SimActor {
                address,
                peer: identity.into(),
                core: Core::with_params(identity, connect_timeout, self.k, self.alpha),
            },
        );
        actor
    }

    pub fn now(&self) -> Tick {
        self.now
    }

    pub fn k(&self) -> usize {
        self.k
    }

    pub fn alpha(&self) -> usize {
        self.alpha
    }

    pub fn peer(&self, actor: ActorId) -> Result<&EndpointAddr, WorldError> {
        self.actors
            .get(&actor)
            .map(|actor| &actor.peer)
            .ok_or(WorldError::UnknownActor(actor))
    }

    pub fn core(&self, actor: ActorId) -> Result<&Core, WorldError> {
        self.actors
            .get(&actor)
            .map(|actor| &actor.core)
            .ok_or(WorldError::UnknownActor(actor))
    }

    pub fn trace(&self) -> &[TraceRecord] {
        &self.trace
    }

    pub fn snapshot(&self) -> WorldSnapshot {
        WorldSnapshot {
            now: self.now,
            pending_events: self.events.len(),
            actors: self
                .actors
                .iter()
                .map(|(&actor, state)| ActorSnapshot {
                    actor,
                    address: state.address,
                    core: state.core.snapshot(),
                })
                .collect(),
        }
    }

    /// Submit a local command at `at` without processing it immediately.
    pub fn command(
        &mut self,
        actor: ActorId,
        at: Tick,
        command: Command,
    ) -> Result<(), WorldError> {
        if !self.actors.contains_key(&actor) {
            return Err(WorldError::UnknownActor(actor));
        }
        self.schedule(at, actor, Input::Command(command), None, None);
        Ok(())
    }

    /// Process the next non-cancelled event.
    ///
    /// Returns `None` when no events remain. Tie-breaking is by scheduling
    /// order, which is deterministic because effects are processed in order.
    pub fn step(&mut self) -> Option<TraceRecord> {
        loop {
            let queued = self.events.pop()?;
            if queued
                .cancel
                .is_some_and(|key| self.cancelled.contains(&key))
            {
                continue;
            }

            self.now = queued.at;
            let actor = queued.actor;
            let state = self
                .actors
                .get_mut(&actor)
                .expect("events are only scheduled for existing actors");
            let outcome = state.core.step(queued.at, queued.input.clone());

            let id = self.next_trace;
            self.next_trace += 1;
            let record = TraceRecord {
                id,
                cause: queued.cause,
                at: queued.at,
                actor,
                revision: state.core.revision(),
                input: queued.input,
                effects: outcome.effects,
                decisions: outcome.decisions,
            };

            for effect in &record.effects {
                self.apply_effect(actor, record.at, record.id, effect);
            }
            self.trace.push(record.clone());
            return Some(record);
        }
    }

    fn schedule(
        &mut self,
        at: Tick,
        actor: ActorId,
        input: Input,
        cause: Option<u64>,
        cancel: Option<CancelKey>,
    ) {
        let seq = self.next_event;
        self.next_event += 1;
        self.events.push(Queued {
            at,
            seq,
            actor,
            input,
            cause,
            cancel,
        });
    }

    fn apply_effect(&mut self, actor: ActorId, at: Tick, cause: u64, effect: &Effect) {
        match effect {
            Effect::Dial { dial, peer } => {
                let source_peer = self.actors[&actor].peer.clone();
                let delay = self.latency;
                let cancel = Some(CancelKey::Dial {
                    source: actor,
                    dial: *dial,
                });

                let target = self
                    .resolve_peer(peer)
                    .filter(|target| *target != actor)
                    .filter(|target| {
                        self.actors
                            .get(target)
                            .is_some_and(|state| state.peer.id == peer.id)
                    });

                match target {
                    Some(target) => {
                        // Deliver inbound before outbound completion so a
                        // single-tick latency still has a deterministic order.
                        self.schedule(
                            at.saturating_add(delay),
                            target,
                            Input::Observation(Observation::InboundSessionConfirmed {
                                peer: source_peer,
                            }),
                            Some(cause),
                            cancel,
                        );
                        self.schedule(
                            at.saturating_add(delay),
                            actor,
                            Input::Observation(Observation::DialFinished {
                                dial: *dial,
                                result: core::DialResult::Connected,
                            }),
                            Some(cause),
                            cancel,
                        );
                    }
                    None => {
                        self.schedule(
                            at.saturating_add(delay),
                            actor,
                            Input::Observation(Observation::DialFinished {
                                dial: *dial,
                                result: core::DialResult::Failed,
                            }),
                            Some(cause),
                            cancel,
                        );
                    }
                }
            }
            Effect::CancelDial { dial } => {
                self.cancelled.insert(CancelKey::Dial {
                    source: actor,
                    dial: *dial,
                });
                self.prune_cancelled_events();
            }
            Effect::ScheduleTimer { timer, at: fire_at } => {
                let cancel = Some(CancelKey::Timer {
                    actor,
                    timer: *timer,
                });
                self.schedule(
                    *fire_at,
                    actor,
                    Input::Observation(Observation::TimerFired { timer: *timer }),
                    Some(cause),
                    cancel,
                );
            }
            Effect::CancelTimer { timer } => {
                self.cancelled.insert(CancelKey::Timer {
                    actor,
                    timer: *timer,
                });
                self.prune_cancelled_events();
            }
            Effect::SendQuery { query, to, target } => {
                let Some(target_actor) = self.resolve_peer(to) else {
                    return;
                };
                if target_actor == actor || self.actors[&target_actor].peer.id != to.id {
                    return;
                }
                let source_peer = self.actors[&actor].peer.clone();
                self.schedule(
                    at.saturating_add(self.latency),
                    target_actor,
                    Input::Observation(Observation::QueryReceived {
                        query: *query,
                        from: source_peer,
                        target: *target,
                    }),
                    Some(cause),
                    None,
                );
            }
            Effect::SendQueryResponse {
                query,
                to,
                contacts,
            } => {
                let Some(target_actor) = self.resolve_peer(to) else {
                    return;
                };
                if target_actor == actor || self.actors[&target_actor].peer.id != to.id {
                    return;
                }
                let source_peer = self.actors[&actor].peer.clone();
                self.schedule(
                    at.saturating_add(self.latency),
                    target_actor,
                    Input::Observation(Observation::QueryResponse {
                        query: *query,
                        from: source_peer,
                        contacts: contacts.clone(),
                    }),
                    Some(cause),
                    None,
                );
            }
        }
    }

    fn prune_cancelled_events(&mut self) {
        self.events.retain(|queued| {
            !queued
                .cancel
                .is_some_and(|key| self.cancelled.contains(&key))
        });
    }

    fn resolve_peer(&self, peer: &EndpointAddr) -> Option<ActorId> {
        self.actors
            .iter()
            .find_map(|(&actor, state)| (state.peer.id == peer.id).then_some(actor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Decision, SessionOrigin, StaleObservation};
    use std::net::Ipv4Addr;

    fn identity(byte: u8) -> EndpointId {
        identity_from_seed([byte; 32])
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, last))
    }

    fn connect(world: &mut World, from: ActorId, to: ActorId, at: Tick) {
        let peer = world.peer(to).unwrap().clone();
        world.command(from, at, Command::Connect { peer }).unwrap();
    }

    #[test]
    fn two_nodes_establish_confirmed_sessions_with_causal_trace() {
        let mut world = World::new(10);
        let alice = world.add_node(identity(0x01), ip(1), 100);
        let bob = world.add_node(identity(0x02), ip(2), 100);

        connect(&mut world, alice, bob, 0);
        while world.step().is_some() {}

        assert_eq!(world.trace().len(), 3);
        let first = &world.trace()[0];
        assert_eq!(first.actor, alice);
        assert_eq!(first.cause, None);
        assert_eq!(first.at, 0);

        let inbound = world
            .trace()
            .iter()
            .find(|record| record.actor == bob)
            .unwrap();
        assert_eq!(inbound.at, 10);
        assert_eq!(inbound.cause, Some(first.id));
        match inbound.decisions.as_slice() {
            [
                Decision::SessionEstablished {
                    session,
                    peer,
                    origin,
                },
                Decision::Routing(_),
            ] => {
                assert_eq!(session.get(), 1);
                assert_eq!(peer, world.peer(alice).unwrap());
                assert_eq!(*origin, SessionOrigin::Inbound);
            }
            other => panic!("unexpected decisions: {other:?}"),
        }
        assert!(
            inbound.input
                == Input::Observation(Observation::InboundSessionConfirmed {
                    peer: world.peer(alice).unwrap().clone(),
                })
        );

        let result = world
            .trace()
            .iter()
            .find(|record| {
                record.actor == alice
                    && matches!(
                        record.decisions.as_slice(),
                        [Decision::SessionEstablished { .. }, Decision::Routing(_)]
                    )
            })
            .unwrap();
        assert_eq!(result.cause, Some(first.id));
        assert_eq!(result.at, 10);

        let alice_session = world.core(alice).unwrap().sessions().next().unwrap().1;
        assert_eq!(alice_session.peer().id, identity(0x02));
        assert_eq!(alice_session.origin(), SessionOrigin::Outbound);

        let bob_session = world.core(bob).unwrap().sessions().next().unwrap().1;
        assert_eq!(bob_session.peer().id, identity(0x01));
        assert_eq!(bob_session.origin(), SessionOrigin::Inbound);
    }

    #[test]
    fn timeout_cancels_pending_dial_and_prevents_late_inbound_session() {
        let mut world = World::new(10);
        let alice = world.add_node(identity(0x01), ip(1), 5);
        let bob = world.add_node(identity(0x02), ip(2), 5);

        connect(&mut world, alice, bob, 0);
        while world.step().is_some() {}

        assert_eq!(world.trace().len(), 2);
        let timeout = &world.trace()[1];
        assert_eq!(timeout.actor, alice);
        assert_eq!(timeout.at, 5);
        match timeout.effects.as_slice() {
            [Effect::CancelDial { dial }] if dial.get() == 1 => {}
            other => panic!("unexpected effects: {other:?}"),
        }
        assert!(world.core(alice).unwrap().sessions().next().is_none());
        assert!(world.core(bob).unwrap().sessions().next().is_none());
        assert_eq!(world.snapshot().pending_events, 0);
    }

    #[test]
    fn unreachable_peer_fails_without_reaching_target() {
        let mut world = World::new(4);
        let alice = world.add_node(identity(0x01), ip(1), 20);
        let bob = world.add_node(identity(0x02), ip(2), 20);

        let wrong_id = EndpointAddr::new(identity(0x99));
        world
            .command(alice, 0, Command::Connect { peer: wrong_id })
            .unwrap();
        while world.step().is_some() {}

        assert!(world.core(alice).unwrap().sessions().next().is_none());
        assert!(world.core(bob).unwrap().sessions().next().is_none());
        assert!(
            world
                .trace()
                .iter()
                .any(|record| matches!(record.decisions.as_slice(), [Decision::DialFailed { .. }]))
        );
    }

    #[test]
    fn canceled_timer_is_pruned_when_dial_completes() {
        let mut world = World::new(4);
        let alice = world.add_node(identity(0x01), ip(1), 100);
        let bob = world.add_node(identity(0x02), ip(2), 100);

        connect(&mut world, alice, bob, 0);
        let first = world.step().unwrap();
        let second = world.step().unwrap();
        let third = world.step().unwrap();

        assert_eq!(world.trace().len(), 3);
        assert_eq!(first.at, 0);
        assert_eq!(second.at, 4);
        assert_eq!(third.at, 4);
        // The dial finish event was scheduled after the timeout event, but the
        // timeout is canceled and removed from the queue.
        assert!(world.snapshot().pending_events == 0);
        assert!(world.trace().iter().all(|record| !matches!(
            record.decisions.as_slice(),
            [Decision::StaleObservationIgnored {
                observation: StaleObservation::Timer(_)
            }]
        )));
    }

    #[test]
    fn new_nodes_bootstrapping_from_a_few_seeds_converge_on_full_tables() {
        let mut world = World::new(5);
        let mut actors = Vec::new();
        actors.push(world.add_node(identity(0), ip(1), 50));
        while world.step().is_some() {}

        for index in 1..10u8 {
            let actor = world.add_node(identity(index), ip(index + 1), 50);
            let mut seeds = vec![world.peer(actors[0]).unwrap().clone()];
            if actors.len() > 1 {
                seeds.push(world.peer(actors[1]).unwrap().clone());
            }
            world
                .command(actor, world.now(), Command::Bootstrap { seeds })
                .unwrap();
            while world.step().is_some() {}
            actors.push(actor);
        }

        let expected = actors.len() - 1;
        for &actor in &actors {
            let routed: Vec<_> = world
                .core(actor)
                .unwrap()
                .routing()
                .snapshot()
                .buckets
                .into_iter()
                .flat_map(|bucket| bucket.entries)
                .map(|entry| entry.id())
                .collect();
            assert_eq!(
                routed.len(),
                expected,
                "actor {} has {} of {} routed peers",
                actor.get(),
                routed.len(),
                expected
            );
            assert_eq!(world.core(actor).unwrap().snapshot().lookup, None);
        }
    }

    #[test]
    fn simulation_k_and_alpha_are_shared_by_every_node() {
        let mut world = World::with_params(5, 3, 2);
        let alice = world.add_node(identity(1), ip(1), 20);
        let bob = world.add_node(identity(2), ip(2), 20);

        assert_eq!(world.k(), 3);
        assert_eq!(world.alpha(), 2);
        assert_eq!(
            world.core(alice).unwrap().routing().snapshot().bucket_size,
            3
        );
        assert_eq!(world.core(bob).unwrap().routing().snapshot().bucket_size, 3);
    }

    #[test]
    fn identical_worlds_produce_identical_traces_and_can_branch() {
        let mut original = World::new(3);
        let alice = original.add_node(identity(0x01), ip(1), 10);
        let bob = original.add_node(identity(0x02), ip(2), 10);
        connect(&mut original, alice, bob, 0);
        while original.step().is_some() {}

        let mut replay = World::new(3);
        let replay_alice = replay.add_node(identity(0x01), ip(1), 10);
        let replay_bob = replay.add_node(identity(0x02), ip(2), 10);
        connect(&mut replay, replay_alice, replay_bob, 0);
        while replay.step().is_some() {}

        assert_eq!(original.trace(), replay.trace());
        assert_eq!(original.snapshot(), replay.snapshot());

        // Branch after the completed connection by issuing another command
        // only in one clone.
        let mut branch = original.clone();
        connect(&mut branch, bob, alice, 20);
        while branch.step().is_some() {}
        assert_eq!(original.trace().len(), 3);
        assert!(branch.trace().len() > original.trace().len());
    }
}
