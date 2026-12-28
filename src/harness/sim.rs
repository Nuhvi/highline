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

use iroh_base::{EndpointAddr, SecretKey};
use serde::{Deserialize, Serialize};

use super::invariants::{self, InvariantViolation};
use crate::Id;
use crate::core::routing::BUCKET_SIZE;
use crate::core::{
    self, Command, Core, CoreSnapshot, DEFAULT_ALPHA, DEFAULT_REQUEST_TIMEOUT, DialId, Effect,
    Input, MaintenanceConfig, Observation, TimerId,
};
use std::time::Duration;

/// Derive a simulated node identity from a deterministic 32-byte seed.
///
/// This is offline Ed25519 key generation: no transport endpoint is bound and
/// no connection is made. It exists for reproducible simulations and is not a
/// source of production keys.
pub fn identity_from_seed(seed: [u8; 32]) -> Id {
    SecretKey::from_bytes(&seed).public().into()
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
    pub at: Duration,
    pub actor: ActorId,
    /// Revision of the actor's core after this transition.
    pub revision: u64,
    pub input: Input,
    pub effects: Vec<Effect>,
    pub decisions: Vec<core::Decision>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldConfig {
    /// Base one-way delay for requests and dial handshakes.
    pub latency: Duration,
    /// Extra one-way delay applied to responses after the peer receives a
    /// request. Zero keeps request and response paths symmetric.
    pub reply_delay: Duration,
    /// Maximum random delivery jitter, sampled in whole milliseconds.
    pub jitter: Duration,
    pub seed: u64,
    pub k: usize,
    pub alpha: usize,
    pub request_timeout: Duration,
    pub maintenance: MaintenanceConfig,
    pub order: EventOrder,
    /// Deterministic probability that a logical delivery is dropped, in
    /// parts per thousand.
    pub loss_per_mille: u16,
    /// Deterministic probability that a delivered message is sent twice, in
    /// parts per thousand.
    pub duplicate_per_mille: u16,
}

impl WorldConfig {
    pub fn new(latency: Duration) -> Self {
        Self {
            latency,
            reply_delay: Duration::ZERO,
            jitter: Duration::ZERO,
            seed: 0,
            k: BUCKET_SIZE,
            alpha: DEFAULT_ALPHA,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            maintenance: MaintenanceConfig::default(),
            order: EventOrder::Fifo,
            loss_per_mille: 0,
            duplicate_per_mille: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventOrder {
    /// Events due at the same time are delivered in scheduling order.
    Fifo,
    /// Each delivery gets a seeded priority, so equal-time events interleave
    /// differently for different seeds while remaining reproducible.
    Seeded,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        // SplitMix64: small, deterministic, and sufficient for simulation.
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn below(&mut self, upper: u64) -> u64 {
        if upper == 0 {
            0
        } else {
            self.next_u64() % upper
        }
    }
}

/// Serializable state of every actor at a point in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub now: Duration,
    pub pending_events: usize,
    pub actors: Vec<ActorSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorSnapshot {
    pub actor: ActorId,
    pub address: IpAddr,
    pub online: bool,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SimActor {
    address: IpAddr,
    peer: EndpointAddr,
    online: bool,
    /// Adversarial policy: FindNode responses advertise only other Sybils.
    sybil: bool,
    core: Core,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum CancelKey {
    Dial { source: ActorId, dial: DialId },
    Timer { actor: ActorId, timer: TimerId },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Work {
    Core {
        input: Input,
        cause: Option<u64>,
        cancel: Option<CancelKey>,
    },
    SetOnline {
        online: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Queued {
    at: Duration,
    seq: u64,
    priority: u64,
    actor: ActorId,
    work: Work,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.seq == other.seq && self.priority == other.priority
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
        // BinaryHeap is a max-heap; reverse so the smallest ordering key wins.
        other
            .at
            .cmp(&self.at)
            .then_with(|| other.priority.cmp(&self.priority))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// A discrete-event simulation of several cores.
#[derive(Clone)]
pub struct World {
    config: WorldConfig,
    rng: Rng,
    now: Duration,
    actors: BTreeMap<ActorId, SimActor>,
    by_peer: BTreeMap<Id, ActorId>,
    sybil_ids: BTreeSet<Id>,
    events: BinaryHeap<Queued>,
    cancelled: BTreeSet<CancelKey>,
    pending_cancels: BTreeMap<CancelKey, usize>,
    online_changes: Vec<(ActorId, bool)>,
    next_actor: u64,
    next_event: u64,
    next_trace: u64,
    trace: Vec<TraceRecord>,
    trace_at: Vec<Duration>,
    capture_trace: bool,
    check_invariants: bool,
    violations: Vec<InvariantViolation>,
}

/// Complete resumable state of a simulation world.
///
/// The checkpoint includes actor cores, queued deliveries with their ordering
/// priorities, the RNG state, cancellations, trace history, and invariant
/// status. Serialize it, restore it elsewhere, and continue with the same
/// future trace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldCheckpoint {
    config: WorldConfig,
    rng: Rng,
    now: Duration,
    actors: BTreeMap<ActorId, SimActor>,
    by_peer: BTreeMap<Id, ActorId>,
    sybil_ids: BTreeSet<Id>,
    pending: Vec<Queued>,
    cancelled: BTreeSet<CancelKey>,
    pending_cancels: Vec<(CancelKey, usize)>,
    online_changes: Vec<(ActorId, bool)>,
    next_actor: u64,
    next_event: u64,
    next_trace: u64,
    trace: Vec<TraceRecord>,
    trace_at: Vec<Duration>,
    capture_trace: bool,
    check_invariants: bool,
    violations: Vec<InvariantViolation>,
}

impl World {
    /// Create an empty world with the default K and per-delivery latency.
    pub fn new(latency: Duration) -> Self {
        Self::with_params(latency, BUCKET_SIZE, DEFAULT_ALPHA)
    }

    /// Create an empty world with a simulation-wide K and the default alpha.
    pub fn with_k(latency: Duration, k: usize) -> Self {
        Self::with_params(latency, k, DEFAULT_ALPHA)
    }

    /// Create an empty world with one simulation-wide K and alpha.
    ///
    /// Both values are applied uniformly to every core. K controls bucket
    /// capacity and the final closest set; alpha controls how many requests
    /// each query may have in flight at once. Nodes do not configure them
    /// independently.
    pub fn with_params(latency: Duration, k: usize, alpha: usize) -> Self {
        let mut config = WorldConfig::new(latency);
        config.k = k;
        config.alpha = alpha;
        Self::with_config(config)
    }

    pub fn with_config(config: WorldConfig) -> Self {
        assert!(config.k > 0, "K must be positive");
        assert!(config.alpha > 0, "alpha must be positive");
        assert!(
            !config.request_timeout.is_zero(),
            "request timeout must be positive"
        );
        assert!(
            config.loss_per_mille <= 1000,
            "loss must be at most 1000 per mille"
        );
        assert!(
            config.duplicate_per_mille <= 1000,
            "duplication must be at most 1000 per mille"
        );
        Self {
            rng: Rng::new(config.seed),
            config,
            now: Duration::ZERO,
            actors: BTreeMap::new(),
            by_peer: BTreeMap::new(),
            sybil_ids: BTreeSet::new(),
            events: BinaryHeap::new(),
            cancelled: BTreeSet::new(),
            pending_cancels: BTreeMap::new(),
            online_changes: Vec::new(),
            next_actor: 1,
            next_event: 1,
            next_trace: 1,
            trace: Vec::new(),
            trace_at: Vec::new(),
            capture_trace: true,
            check_invariants: false,
            violations: Vec::new(),
        }
    }

    pub fn config(&self) -> &WorldConfig {
        &self.config
    }

    /// Check protocol and world invariants after every core transition.
    pub fn enable_invariant_checks(&mut self) {
        self.check_invariants = true;
    }

    /// Disable per-step invariant checks for throughput-focused runs.
    pub fn disable_invariant_checks(&mut self) {
        self.check_invariants = false;
    }

    /// Stop retaining full trace records. The world still keeps just enough
    /// timing metadata for incremental invariant checks and streaming
    /// consumers, which avoids quadratic memory growth for long UI runs.
    pub fn disable_trace_history(&mut self) {
        self.capture_trace = false;
        self.trace.clear();
        self.trace.shrink_to_fit();
    }

    pub(crate) fn trace_record_count(&self) -> u64 {
        self.next_trace.saturating_sub(1)
    }

    pub(crate) fn trace_time_at(&self, index: usize) -> Option<Duration> {
        self.trace_at.get(index).copied()
    }

    pub fn violations(&self) -> &[InvariantViolation] {
        &self.violations
    }

    /// Remove scripted commands and online/offline actions that have not run
    /// yet, while keeping protocol timers and pending deliveries. This freezes
    /// the current network state for an isolated preview query.
    pub fn clear_scheduled_commands(&mut self) {
        let mut pending = Vec::with_capacity(self.events.len());
        while let Some(event) = self.events.pop() {
            let scripted = matches!(
                event.work,
                Work::SetOnline { .. }
                    | Work::Core {
                        input: Input::Command(_),
                        ..
                    }
            );
            if !scripted {
                pending.push(event);
            }
        }
        self.events = BinaryHeap::from(pending);
    }

    /// True when at least one queued delivery or action remains.
    pub fn has_pending_work(&self) -> bool {
        !self.events.is_empty()
    }

    /// True when no deliveries remain and no core has an active query.
    pub fn is_quiescent(&self) -> bool {
        self.events.is_empty()
            && self
                .actors
                .values()
                .all(|actor| !actor.core.has_active_queries())
    }

    fn checkpoint_inner(&self, include_trace: bool) -> WorldCheckpoint {
        WorldCheckpoint {
            config: self.config.clone(),
            rng: self.rng.clone(),
            now: self.now,
            actors: self.actors.clone(),
            by_peer: self.by_peer.clone(),
            sybil_ids: self.sybil_ids.clone(),
            pending: self.events.clone().into_vec(),
            cancelled: self.cancelled.clone(),
            pending_cancels: self
                .pending_cancels
                .iter()
                .map(|(key, count)| (*key, *count))
                .collect(),
            online_changes: self.online_changes.clone(),
            next_actor: self.next_actor,
            next_event: self.next_event,
            next_trace: self.next_trace,
            trace: if include_trace {
                self.trace.clone()
            } else {
                Vec::new()
            },
            trace_at: if include_trace {
                self.trace_at.clone()
            } else {
                Vec::new()
            },
            capture_trace: self.capture_trace,
            check_invariants: self.check_invariants,
            violations: self.violations.clone(),
        }
    }

    pub fn checkpoint(&self) -> WorldCheckpoint {
        self.checkpoint_inner(true)
    }

    /// A resumable checkpoint without the accumulated trace history. Useful
    /// for periodic UI snapshots that only need the current network state.
    pub fn state_checkpoint(&self) -> WorldCheckpoint {
        self.checkpoint_inner(false)
    }

    pub fn from_checkpoint(checkpoint: WorldCheckpoint) -> Self {
        Self {
            config: checkpoint.config,
            rng: checkpoint.rng,
            now: checkpoint.now,
            actors: checkpoint.actors,
            by_peer: checkpoint.by_peer,
            sybil_ids: checkpoint.sybil_ids,
            events: BinaryHeap::from(checkpoint.pending),
            cancelled: checkpoint.cancelled,
            pending_cancels: checkpoint.pending_cancels.into_iter().collect(),
            online_changes: checkpoint.online_changes,
            next_actor: checkpoint.next_actor,
            next_event: checkpoint.next_event,
            next_trace: checkpoint.next_trace,
            trace: checkpoint.trace,
            trace_at: checkpoint.trace_at,
            capture_trace: checkpoint.capture_trace,
            check_invariants: checkpoint.check_invariants,
            violations: checkpoint.violations,
        }
    }

    /// Add an online node with its own core and endpoint ID.
    ///
    /// Simulated contacts use an [`EndpointAddr`] containing only the endpoint
    /// ID. Network location remains separate world metadata.
    pub fn add_node(
        &mut self,
        identity: Id,
        address: IpAddr,
        connect_timeout: Duration,
    ) -> ActorId {
        self.add_node_with_online(identity, address, connect_timeout, true)
    }

    /// Add a node that starts offline and can later be brought online with a
    /// scheduled [`World::set_online`] action.
    pub fn add_node_offline(
        &mut self,
        identity: Id,
        address: IpAddr,
        connect_timeout: Duration,
    ) -> ActorId {
        self.add_node_with_online(identity, address, connect_timeout, false)
    }

    pub fn add_node_with_online(
        &mut self,
        identity: Id,
        address: IpAddr,
        connect_timeout: Duration,
        online: bool,
    ) -> ActorId {
        let actor = ActorId(self.next_actor);
        self.next_actor += 1;
        self.by_peer.insert(identity, actor);
        self.actors.insert(
            actor,
            SimActor {
                address,
                peer: EndpointAddr::new(identity.into()),
                online,
                sybil: false,
                core: Core::with_maintenance(
                    identity,
                    connect_timeout,
                    self.config.request_timeout,
                    self.config.k,
                    self.config.alpha,
                    self.config.maintenance,
                ),
            },
        );
        actor
    }

    pub fn now(&self) -> Duration {
        self.now
    }

    /// Mark an actor as an adversarial Sybil for response-policy simulation.
    ///
    /// The core still runs the normal protocol state machine. The harness
    /// redacts honest contacts from this actor's FindNode responses, matching
    /// an attacker that refuses to refer queries to honest peers.
    pub fn mark_sybil(&mut self, actor: ActorId) -> Result<(), WorldError> {
        let state = self
            .actors
            .get_mut(&actor)
            .ok_or(WorldError::UnknownActor(actor))?;
        state.sybil = true;
        self.sybil_ids.insert(state.peer.id.into());
        Ok(())
    }

    /// Drain online/offline transitions processed since the last call.
    pub fn take_online_changes(&mut self) -> Vec<(ActorId, bool)> {
        std::mem::take(&mut self.online_changes)
    }

    pub fn k(&self) -> usize {
        self.config.k
    }

    pub fn alpha(&self) -> usize {
        self.config.alpha
    }

    pub(crate) fn actor_is_sybil(&self, actor: ActorId) -> bool {
        self.actors.get(&actor).is_some_and(|state| state.sybil)
    }

    pub fn is_online(&self, actor: ActorId) -> Result<bool, WorldError> {
        self.actors
            .get(&actor)
            .map(|actor| actor.online)
            .ok_or(WorldError::UnknownActor(actor))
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
                    online: state.online,
                    core: state.core.snapshot(),
                })
                .collect(),
        }
    }

    /// Submit a local command at `at` without processing it immediately.
    pub fn command(
        &mut self,
        actor: ActorId,
        at: Duration,
        command: Command,
    ) -> Result<(), WorldError> {
        if !self.actors.contains_key(&actor) {
            return Err(WorldError::UnknownActor(actor));
        }
        self.schedule_core(at, actor, Input::Command(command), None, None);
        Ok(())
    }

    /// Schedule an actor going offline or coming back online.
    ///
    /// An offline actor receives no network inputs. Its local timers continue
    /// to run so pending dials and requests reach their deadlines rather than
    /// leaving dangling protocol state when it returns.
    pub fn set_online(
        &mut self,
        actor: ActorId,
        at: Duration,
        online: bool,
    ) -> Result<(), WorldError> {
        if !self.actors.contains_key(&actor) {
            return Err(WorldError::UnknownActor(actor));
        }
        self.schedule_work(at, actor, Work::SetOnline { online });
        Ok(())
    }

    /// Process the next non-cancelled event.
    ///
    /// Returns `None` when no events remain. Tie-breaking is by scheduling
    /// order, or by seeded priority when [`EventOrder::Seeded`] is selected.
    pub fn step(&mut self) -> Option<TraceRecord> {
        loop {
            let queued = self.events.pop()?;
            let mut was_cancelled = false;
            if let Work::Core {
                cancel: Some(key), ..
            } = &queued.work
            {
                let key = *key;
                was_cancelled = self.cancelled.contains(&key);
                let remaining = self
                    .pending_cancels
                    .get_mut(&key)
                    .map(|count| {
                        *count = count.saturating_sub(1);
                        *count
                    })
                    .unwrap_or(0);
                if remaining == 0 {
                    self.pending_cancels.remove(&key);
                    self.cancelled.remove(&key);
                }
            }
            if was_cancelled {
                continue;
            }

            self.now = queued.at;
            let actor = queued.actor;
            match queued.work {
                Work::SetOnline { online } => {
                    if let Some(state) = self.actors.get_mut(&actor)
                        && state.online != online
                    {
                        state.online = online;
                        self.online_changes.push((actor, online));
                    }
                    continue;
                }
                Work::Core { input, cause, .. } => {
                    let sybil = self.actors.get(&actor).is_some_and(|state| state.sybil);
                    let revision;
                    let mut effects;
                    let decisions;
                    {
                        let World {
                            actors,
                            by_peer,
                            sybil_ids,
                            ..
                        } = self;
                        let state = actors
                            .get_mut(&actor)
                            .expect("events are only scheduled for existing actors");
                        if !state.online && drops_while_offline(&input) {
                            continue;
                        }
                        let outcome = state.core.step(queued.at, input.clone());
                        if sybil {
                            // Sybil routing tables are attacker-controlled: they
                            // retain only the Sybil fleet, never honest peers.
                            state.core.retain_routes(|id| sybil_ids.contains(&id));
                        }
                        revision = state.core.revision();
                        effects = outcome.effects;
                        decisions = outcome.decisions;
                        if sybil {
                            for effect in &mut effects {
                                if let Effect::SendResponse {
                                    kind: crate::core::ResponseKind::FindNode { contacts },
                                    ..
                                } = effect
                                {
                                    contacts.retain(|contact| {
                                        by_peer
                                            .get(&Id::from(contact.id))
                                            .and_then(|actor| actors.get(actor))
                                            .is_some_and(|actor| actor.sybil)
                                    });
                                }
                            }
                        }
                    }

                    let id = self.next_trace;
                    self.next_trace += 1;
                    let record = TraceRecord {
                        id,
                        cause,
                        at: queued.at,
                        actor,
                        revision,
                        input,
                        effects,
                        decisions,
                    };

                    for effect in &record.effects {
                        self.apply_effect(actor, record.at, record.id, effect);
                    }
                    self.trace_at.push(record.at);
                    if self.capture_trace {
                        self.trace.push(record.clone());
                    }
                    if self.check_invariants {
                        let violations = invariants::check_step(self, &record);
                        self.violations.extend(violations);
                    }
                    return Some(record);
                }
            }
        }
    }

    fn jitter_delay(&mut self) -> Duration {
        let max_millis = u64::try_from(self.config.jitter.as_millis()).unwrap_or(u64::MAX);
        if max_millis == 0 {
            Duration::ZERO
        } else {
            Duration::from_millis(self.rng.below(max_millis.saturating_add(1)))
        }
    }

    fn request_delay(&mut self) -> Duration {
        self.config.latency.saturating_add(self.jitter_delay())
    }

    fn reply_delay(&mut self) -> Duration {
        self.config.reply_delay.saturating_add(self.jitter_delay())
    }

    fn packet_lost(&mut self) -> bool {
        self.config.loss_per_mille > 0
            && self.rng.below(1000) < u64::from(self.config.loss_per_mille)
    }

    fn packet_duplicated(&mut self) -> bool {
        self.config.duplicate_per_mille > 0
            && self.rng.below(1000) < u64::from(self.config.duplicate_per_mille)
    }

    fn priority(&mut self) -> u64 {
        match self.config.order {
            EventOrder::Fifo => 0,
            EventOrder::Seeded => self.rng.next_u64(),
        }
    }

    fn schedule_core(
        &mut self,
        at: Duration,
        actor: ActorId,
        input: Input,
        cause: Option<u64>,
        cancel: Option<CancelKey>,
    ) {
        self.schedule_work(
            at,
            actor,
            Work::Core {
                input,
                cause,
                cancel,
            },
        );
    }

    fn schedule_work(&mut self, at: Duration, actor: ActorId, work: Work) {
        let seq = self.next_event;
        self.next_event += 1;
        let priority = self.priority();
        if let Work::Core {
            cancel: Some(key), ..
        } = &work
        {
            *self.pending_cancels.entry(*key).or_insert(0) += 1;
        }
        self.events.push(Queued {
            at,
            seq,
            priority,
            actor,
            work,
        });
    }

    fn apply_effect(&mut self, actor: ActorId, at: Duration, cause: u64, effect: &Effect) {
        match effect {
            Effect::Dial { dial, peer } => {
                if !self.actors[&actor].online {
                    return;
                }
                let source_peer = self.actors[&actor].peer.clone();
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
                    Some(target) if self.actors[&target].online => {
                        if self.packet_lost() {
                            return;
                        }
                        let requested_at = at.saturating_add(self.request_delay());
                        self.schedule_core(
                            requested_at,
                            target,
                            Input::Observation(Observation::InboundSessionConfirmed {
                                peer: source_peer.clone(),
                            }),
                            Some(cause),
                            cancel,
                        );
                        if self.packet_duplicated() {
                            let duplicate_at = requested_at.saturating_add(self.jitter_delay());
                            self.schedule_core(
                                duplicate_at,
                                target,
                                Input::Observation(Observation::InboundSessionConfirmed {
                                    peer: source_peer,
                                }),
                                Some(cause),
                                cancel,
                            );
                        }

                        if self.packet_lost() {
                            return;
                        }
                        let completed_at = requested_at.saturating_add(self.reply_delay());
                        self.schedule_core(
                            completed_at,
                            actor,
                            Input::Observation(Observation::DialFinished {
                                dial: *dial,
                                result: core::DialResult::Connected,
                            }),
                            Some(cause),
                            cancel,
                        );
                        if self.packet_duplicated() {
                            let duplicate_at = completed_at.saturating_add(self.jitter_delay());
                            self.schedule_core(
                                duplicate_at,
                                actor,
                                Input::Observation(Observation::DialFinished {
                                    dial: *dial,
                                    result: core::DialResult::Connected,
                                }),
                                Some(cause),
                                cancel,
                            );
                        }
                    }
                    Some(_) => {
                        // A known but offline peer silently drops the dial.
                        // The caller's dial timeout is the only notification.
                    }
                    None => {
                        // No online peer has this identity: this is the
                        // transport's local resolution failure, not a packet
                        // that can be lost on an established path.
                        let delay = self.request_delay();
                        self.schedule_core(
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
                let key = CancelKey::Dial {
                    source: actor,
                    dial: *dial,
                };
                if self.pending_cancels.contains_key(&key) {
                    self.cancelled.insert(key);
                }
            }
            Effect::ScheduleTimer { timer, at: fire_at } => {
                let cancel = Some(CancelKey::Timer {
                    actor,
                    timer: *timer,
                });
                self.schedule_core(
                    *fire_at,
                    actor,
                    Input::Observation(Observation::TimerFired { timer: *timer }),
                    Some(cause),
                    cancel,
                );
            }
            Effect::CancelTimer { timer } => {
                let key = CancelKey::Timer {
                    actor,
                    timer: *timer,
                };
                if self.pending_cancels.contains_key(&key) {
                    self.cancelled.insert(key);
                }
            }
            Effect::SendRequest { request, to, kind } => {
                let Some(target_actor) = self.resolve_peer(to) else {
                    return;
                };
                if !self.actors[&actor].online
                    || !self.actors[&target_actor].online
                    || target_actor == actor
                    || self.actors[&target_actor].peer.id != to.id
                {
                    return;
                }
                if self.packet_lost() {
                    return;
                }
                let source_peer = self.actors[&actor].peer.clone();
                let received_at = at.saturating_add(self.request_delay());
                self.schedule_core(
                    received_at,
                    target_actor,
                    Input::Observation(Observation::RequestReceived {
                        request: *request,
                        from: source_peer.clone(),
                        kind: kind.clone(),
                    }),
                    Some(cause),
                    None,
                );
                if self.packet_duplicated() {
                    let duplicate_at = received_at.saturating_add(self.jitter_delay());
                    self.schedule_core(
                        duplicate_at,
                        target_actor,
                        Input::Observation(Observation::RequestReceived {
                            request: *request,
                            from: source_peer,
                            kind: kind.clone(),
                        }),
                        Some(cause),
                        None,
                    );
                }
            }
            Effect::SendResponse { request, to, kind } => {
                let Some(target_actor) = self.resolve_peer(to) else {
                    return;
                };
                if !self.actors[&actor].online
                    || !self.actors[&target_actor].online
                    || target_actor == actor
                    || self.actors[&target_actor].peer.id != to.id
                {
                    return;
                }
                if self.packet_lost() {
                    return;
                }
                let source_peer = self.actors[&actor].peer.clone();
                let received_at = at
                    .saturating_add(self.config.latency)
                    .saturating_add(self.reply_delay());
                self.schedule_core(
                    received_at,
                    target_actor,
                    Input::Observation(Observation::ResponseReceived {
                        request: *request,
                        from: source_peer.clone(),
                        kind: kind.clone(),
                    }),
                    Some(cause),
                    None,
                );
                if self.packet_duplicated() {
                    let duplicate_at = received_at.saturating_add(self.jitter_delay());
                    self.schedule_core(
                        duplicate_at,
                        target_actor,
                        Input::Observation(Observation::ResponseReceived {
                            request: *request,
                            from: source_peer,
                            kind: kind.clone(),
                        }),
                        Some(cause),
                        None,
                    );
                }
            }
        }
    }

    fn resolve_peer(&self, peer: &EndpointAddr) -> Option<ActorId> {
        self.by_peer.get(&Id::from(peer.id)).copied()
    }
}

fn drops_while_offline(input: &Input) -> bool {
    match input {
        Input::Command(_) => true,
        Input::Observation(
            Observation::DialFinished { .. }
            | Observation::InboundSessionConfirmed { .. }
            | Observation::RequestReceived { .. }
            | Observation::ResponseReceived { .. },
        ) => true,
        Input::Observation(Observation::TimerFired { .. }) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Id;
    use crate::core::{Decision, SessionOrigin, StaleObservation};
    use std::net::Ipv4Addr;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn identity(byte: u8) -> Id {
        identity_from_seed([byte; 32])
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, last))
    }

    fn connect(world: &mut World, from: ActorId, to: ActorId, at: Duration) {
        let peer = world.peer(to).unwrap().clone();
        world.command(from, at, Command::Connect { peer }).unwrap();
    }

    #[test]
    fn two_nodes_establish_confirmed_sessions_with_causal_trace() {
        let mut world = World::new(ms(10));
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}

        assert_eq!(world.trace().len(), 3);
        let first = &world.trace()[0];
        assert_eq!(first.actor, alice);
        assert_eq!(first.cause, None);
        assert_eq!(first.at, ms(0));

        let inbound = world
            .trace()
            .iter()
            .find(|record| record.actor == bob)
            .unwrap();
        assert_eq!(inbound.at, ms(10));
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
        assert_eq!(result.at, ms(10));

        let alice_session = world.core(alice).unwrap().sessions().next().unwrap().1;
        assert_eq!(Id::from(alice_session.peer().id), identity(0x02));
        assert_eq!(alice_session.origin(), SessionOrigin::Outbound);

        let bob_session = world.core(bob).unwrap().sessions().next().unwrap().1;
        assert_eq!(Id::from(bob_session.peer().id), identity(0x01));
        assert_eq!(bob_session.origin(), SessionOrigin::Inbound);
    }

    #[test]
    fn timeout_cancels_pending_dial_and_prevents_late_inbound_session() {
        let mut world = World::new(ms(10));
        let alice = world.add_node(identity(0x01), ip(1), ms(5));
        let bob = world.add_node(identity(0x02), ip(2), ms(5));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}

        assert_eq!(world.trace().len(), 2);
        let timeout = &world.trace()[1];
        assert_eq!(timeout.actor, alice);
        assert_eq!(timeout.at, ms(5));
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
        let mut world = World::new(ms(4));
        let alice = world.add_node(identity(0x01), ip(1), ms(20));
        let bob = world.add_node(identity(0x02), ip(2), ms(20));

        let wrong_id = EndpointAddr::new(identity(0x99).into());
        world
            .command(alice, ms(0), Command::Connect { peer: wrong_id })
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
    fn canceled_timer_is_lazily_ignored_when_dial_completes() {
        let mut world = World::new(ms(4));
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));

        connect(&mut world, alice, bob, ms(0));
        let first = world.step().unwrap();
        let second = world.step().unwrap();
        let third = world.step().unwrap();

        assert_eq!(world.trace().len(), 3);
        assert_eq!(first.at, ms(0));
        assert_eq!(second.at, ms(4));
        assert_eq!(third.at, ms(4));
        // The canceled timeout stays queued for lazy disposal but produces no
        // transition when it is eventually popped.
        while world.step().is_some() {}
        assert_eq!(world.trace().len(), 3);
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
        let mut world = World::new(ms(5));
        let mut actors = Vec::new();
        actors.push(world.add_node(identity(0), ip(1), ms(50)));
        while world.step().is_some() {}

        for index in 1..10u8 {
            let actor = world.add_node(identity(index), ip(index + 1), ms(50));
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
            assert!(world.core(actor).unwrap().snapshot().queries.is_empty());
        }
    }

    #[test]
    fn simulation_k_and_alpha_are_shared_by_every_node() {
        let mut world = World::with_params(ms(5), 3, 2);
        let alice = world.add_node(identity(1), ip(1), ms(20));
        let bob = world.add_node(identity(2), ip(2), ms(20));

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
        let mut original = World::new(ms(3));
        let alice = original.add_node(identity(0x01), ip(1), ms(10));
        let bob = original.add_node(identity(0x02), ip(2), ms(10));
        connect(&mut original, alice, bob, ms(0));
        while original.step().is_some() {}

        let mut replay = World::new(ms(3));
        let replay_alice = replay.add_node(identity(0x01), ip(1), ms(10));
        let replay_bob = replay.add_node(identity(0x02), ip(2), ms(10));
        connect(&mut replay, replay_alice, replay_bob, ms(0));
        while replay.step().is_some() {}

        assert_eq!(original.trace(), replay.trace());
        assert_eq!(original.snapshot(), replay.snapshot());

        // Branch after the completed connection by issuing another command
        // only in one clone.
        let mut branch = original.clone();
        connect(&mut branch, bob, alice, ms(20));
        while branch.step().is_some() {}
        assert_eq!(original.trace().len(), 3);
        assert!(branch.trace().len() > original.trace().len());
    }

    fn config(
        latency: u64,
        jitter: u64,
        seed: u64,
        order: EventOrder,
        request_timeout: u64,
    ) -> WorldConfig {
        WorldConfig {
            latency: ms(latency),
            reply_delay: Duration::ZERO,
            jitter: ms(jitter),
            seed,
            k: 8,
            alpha: 3,
            request_timeout: ms(request_timeout),
            maintenance: MaintenanceConfig::default(),
            order,
            loss_per_mille: 0,
            duplicate_per_mille: 0,
        }
    }

    fn seeded_run(seed: u64, jitter: u64) -> World {
        let mut world = World::with_config(config(5, jitter, seed, EventOrder::Seeded, 100));
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));
        let carol = world.add_node(identity(0x03), ip(3), ms(100));
        connect(&mut world, alice, bob, ms(0));
        connect(&mut world, bob, carol, ms(0));
        connect(&mut world, alice, carol, ms(0));
        while world.step().is_some() {}
        world
    }

    #[test]
    fn seeded_jitter_and_order_are_reproducible_and_vary_across_seeds() {
        let first = seeded_run(7, 4);
        let replay = seeded_run(7, 4);
        assert_eq!(first.trace(), replay.trace());
        assert_eq!(first.snapshot(), replay.snapshot());
        assert!(
            first
                .trace()
                .iter()
                .any(|record| record.at > ms(5) && record.at < ms(100))
        );

        let mut outcomes = BTreeSet::new();
        for seed in 0..8 {
            let run = seeded_run(seed, 4);
            let signature: Vec<_> = run
                .trace()
                .iter()
                .map(|record| (record.at, record.actor, record.id))
                .collect();
            outcomes.insert(signature);
        }
        assert!(
            outcomes.len() > 1,
            "seeded order and jitter should explore more than one delivery schedule"
        );
    }

    #[test]
    fn offline_dial_times_out_and_rejoined_node_can_connect() {
        let mut world = World::with_config(config(3, 0, 0, EventOrder::Fifo, 10));
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(10));
        let bob = world.add_node_offline(identity(0x02), ip(2), ms(10));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}

        assert!(!world.is_online(bob).unwrap());
        assert!(world.core(alice).unwrap().sessions().next().is_none());
        assert!(world.core(bob).unwrap().sessions().next().is_none());
        assert!(
            world.trace().iter().any(|record| matches!(
                record.decisions.as_slice(),
                [Decision::DialTimedOut { .. }]
            ))
        );

        world.set_online(bob, ms(20), true).unwrap();
        connect(&mut world, alice, bob, ms(21));
        while world.step().is_some() {}

        assert!(world.is_online(bob).unwrap());
        let alice_peer: Id = world
            .core(alice)
            .unwrap()
            .sessions()
            .next()
            .unwrap()
            .1
            .peer()
            .id
            .into();
        let bob_peer: Id = world
            .core(bob)
            .unwrap()
            .sessions()
            .next()
            .unwrap()
            .1
            .peer()
            .id
            .into();
        assert_eq!(alice_peer, identity(0x02));
        assert_eq!(bob_peer, identity(0x01));
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }

    #[test]
    fn total_loss_drops_dials_until_the_deadline_fires() {
        let mut config = config(5, 0, 0, EventOrder::Fifo, 20);
        config.loss_per_mille = 1000;
        let mut world = World::with_config(config);
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(10));
        let bob = world.add_node(identity(0x02), ip(2), ms(10));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}

        assert!(world.core(alice).unwrap().sessions().next().is_none());
        assert!(world.core(bob).unwrap().sessions().next().is_none());
        assert!(
            world.trace().iter().any(|record| matches!(
                record.decisions.as_slice(),
                [Decision::DialTimedOut { .. }]
            ))
        );
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }

    #[test]
    fn duplicate_delivery_replays_requests_and_is_ignored_when_already_answered() {
        let mut config = config(5, 0, 1, EventOrder::Seeded, 100);
        config.duplicate_per_mille = 1000;
        let mut world = World::with_config(config);
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}
        let bob_peer = world.peer(bob).unwrap().clone();
        let start = world.now().saturating_add(ms(1));
        world
            .command(
                alice,
                start,
                Command::Bootstrap {
                    seeds: vec![bob_peer],
                },
            )
            .unwrap();
        while world.step().is_some() {}

        let received = world
            .trace()
            .iter()
            .filter(|record| {
                matches!(
                    &record.input,
                    Input::Observation(Observation::RequestReceived { .. })
                )
            })
            .count();
        let answered = world
            .trace()
            .iter()
            .filter(|record| {
                record
                    .decisions
                    .iter()
                    .any(|decision| matches!(decision, Decision::RequestAnswered { .. }))
            })
            .count();
        let ignored = world
            .trace()
            .iter()
            .filter(|record| {
                record.decisions.iter().any(|decision| {
                    matches!(
                        decision,
                        Decision::RequestIgnored {
                            reason: crate::core::RequestIgnoreReason::NotInFlight,
                            ..
                        }
                    )
                })
            })
            .count();
        assert!(received >= 2, "expected duplicate request deliveries");
        assert_eq!(answered, received);
        assert!(ignored >= 1, "duplicate response should be ignored");
        assert_eq!(world.core(alice).unwrap().sessions().count(), 1);
        assert_eq!(world.core(bob).unwrap().sessions().count(), 1);
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }

    #[test]
    fn reply_delay_asymmetrically_delays_dial_completion_and_responses() {
        let mut config = config(5, 0, 0, EventOrder::Fifo, 100);
        config.reply_delay = ms(9);
        let mut world = World::with_config(config);
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));
        let bob_identity = identity(0x02);

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}
        let inbound = world
            .trace()
            .iter()
            .find(|record| {
                matches!(
                    record.input,
                    Input::Observation(Observation::InboundSessionConfirmed { .. })
                )
            })
            .unwrap();
        let finish = world
            .trace()
            .iter()
            .find(|record| {
                record.decisions.iter().any(|decision| {
                    matches!(
                        decision,
                        Decision::SessionEstablished {
                            origin: SessionOrigin::Outbound,
                            ..
                        }
                    )
                })
            })
            .unwrap();
        assert_eq!(inbound.at, ms(5));
        assert_eq!(finish.at, ms(14));

        let request_at = world.now().saturating_add(ms(1));
        world
            .command(
                alice,
                request_at,
                Command::FindNode {
                    target: Id::from(bob_identity),
                },
            )
            .unwrap();
        while world.step().is_some() {}
        let request_received = world
            .trace()
            .iter()
            .find(|record| {
                matches!(
                    &record.input,
                    Input::Observation(Observation::RequestReceived { .. })
                )
            })
            .unwrap();
        let response_received = world
            .trace()
            .iter()
            .find(|record| {
                matches!(
                    &record.input,
                    Input::Observation(Observation::ResponseReceived { .. })
                )
            })
            .unwrap();
        assert_eq!(request_received.at, request_at.saturating_add(ms(5)));
        assert_eq!(
            response_received.at,
            request_received.at.saturating_add(ms(14))
        );
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }

    #[test]
    fn checkpoint_roundtrip_resumes_the_identical_future_trace() {
        let mut config = config(5, 3, 42, EventOrder::Seeded, 100);
        config.reply_delay = ms(4);
        config.loss_per_mille = 150;
        config.duplicate_per_mille = 200;
        let mut world = World::with_config(config);
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(100));
        let bob = world.add_node(identity(0x02), ip(2), ms(100));
        let carol = world.add_node(identity(0x03), ip(3), ms(100));
        connect(&mut world, alice, bob, ms(0));
        connect(&mut world, bob, carol, ms(0));
        connect(&mut world, alice, carol, ms(0));

        for _ in 0..5 {
            world.step();
        }
        let checkpoint = world.checkpoint();
        let encoded = serde_json::to_string(&checkpoint).unwrap();
        let decoded = serde_json::from_str(&encoded).unwrap();
        let mut restored = World::from_checkpoint(decoded);
        let mut original = world.clone();

        let mut original_future = Vec::new();
        while let Some(record) = original.step() {
            original_future.push(record);
        }
        let mut restored_future = Vec::new();
        while let Some(record) = restored.step() {
            restored_future.push(record);
        }
        assert_eq!(original_future, restored_future);
        assert_eq!(original.trace(), restored.trace());
        assert_eq!(original.snapshot(), restored.snapshot());
        assert!(
            original.violations().is_empty(),
            "{:?}",
            original.violations()
        );
        assert!(
            restored.violations().is_empty(),
            "{:?}",
            restored.violations()
        );
    }

    #[test]
    fn maintenance_ping_refreshes_live_route_and_timeouts_evict_offline_peer() {
        let mut cfg = config(2, 0, 0, EventOrder::Fifo, 20);
        cfg.maintenance = MaintenanceConfig {
            refresh_interval: ms(10_000),
            ping_interval: ms(5),
            stale_timeout: ms(1000),
            ping_backoff: Duration::ZERO,
        };
        let mut world = World::with_config(cfg);
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(10));
        let bob = world.add_node(identity(0x02), ip(2), ms(10));
        let bob_id = identity(0x02);

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}
        assert!(world.core(alice).unwrap().routing().get(bob_id).is_some());

        world.command(alice, ms(10), Command::Maintain).unwrap();
        while world.step().is_some() {}
        assert!(world.trace().iter().any(|record| {
            record.decisions.iter().any(|decision| {
                matches!(
                    decision,
                    Decision::RequestCompleted {
                        kind: crate::core::RequestKind::Ping,
                        ..
                    }
                )
            })
        }));
        assert_eq!(
            world
                .core(alice)
                .unwrap()
                .routing()
                .get(bob_id)
                .unwrap()
                .last_seen(),
            ms(14)
        );

        world.set_online(bob, ms(20), false).unwrap();
        while world.step().is_some() {}
        for at in [ms(25), ms(50)] {
            world.command(alice, at, Command::Maintain).unwrap();
            while world.step().is_some() {}
        }
        assert!(world.core(alice).unwrap().routing().get(bob_id).is_none());
        let probe_timeouts = world
            .trace()
            .iter()
            .flat_map(|record| record.decisions.iter())
            .filter(|decision| matches!(decision, Decision::RequestTimedOut { query: None, .. }))
            .count();
        assert_eq!(probe_timeouts, 2);
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }

    #[test]
    fn query_request_to_offline_peer_times_out_and_succeeds_after_rejoin() {
        let mut world = World::with_config(config(2, 0, 0, EventOrder::Fifo, 10));
        world.enable_invariant_checks();
        let alice = world.add_node(identity(0x01), ip(1), ms(20));
        let bob = world.add_node(identity(0x02), ip(2), ms(20));

        connect(&mut world, alice, bob, ms(0));
        while world.step().is_some() {}
        let bob_peer = world.peer(bob).unwrap().clone();

        let online_until = world.now().saturating_add(ms(1));
        world.set_online(bob, online_until, false).unwrap();
        let start_at = online_until.saturating_add(ms(1));
        world
            .command(
                alice,
                start_at,
                Command::Bootstrap {
                    seeds: vec![bob_peer.clone()],
                },
            )
            .unwrap();
        while world.step().is_some() {}

        let completed: Vec<_> = world
            .trace()
            .iter()
            .filter_map(|record| {
                record.decisions.iter().find_map(|decision| match decision {
                    Decision::QueryCompleted { closest, .. } => Some(closest.clone()),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(completed.len(), 1);
        assert!(completed[0].iter().all(|entry| entry.id != Id::from(bob_peer.id)));

        let rejoin_at = world.now().saturating_add(ms(1));
        world.set_online(bob, rejoin_at, true).unwrap();
        world
            .command(
                alice,
                rejoin_at.saturating_add(ms(1)),
                Command::Bootstrap {
                    seeds: vec![bob_peer.clone()],
                },
            )
            .unwrap();
        while world.step().is_some() {}

        let final_closest = world
            .trace()
            .iter()
            .rev()
            .find_map(|record| {
                record.decisions.iter().find_map(|decision| match decision {
                    Decision::QueryCompleted { closest, .. } => Some(closest.clone()),
                    _ => None,
                })
            })
            .unwrap();
        assert!(final_closest.iter().any(|entry| entry.id == Id::from(bob_peer.id)));
        assert!(world.trace().iter().any(|record| {
            record
                .decisions
                .iter()
                .any(|decision| matches!(decision, Decision::RequestTimedOut { .. }))
        }));
        assert!(world.violations().is_empty(), "{:?}", world.violations());
    }
}
