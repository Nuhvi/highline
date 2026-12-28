//! Deterministic per-node protocol state machine.
//!
//! A [`Core`] performs no I/O and has no access to wall-clock time, randomness,
//! or other nodes. The environment drives it with [`Input`] values and receives
//! [`Effect`] values back. [`Decision`] values explain what happened and are
//! intended for simulation traces and tests, not for changing behavior.
//!
//! Connection admission is deliberately split from transport setup. A
//! transport adapter may submit an inbound session only after the QUIC
//! handshake has been confirmed. Early-data requests will be represented by a
//! separate input carrying their authentication level rather than by this
//! confirmed-session notification.

pub(crate) mod closest_nodes;
pub(crate) mod dht_size;
pub(crate) mod distance;
pub mod id;
pub mod query;
pub mod routing;

use std::collections::BTreeMap;
use std::time::Duration;

use iroh_base::EndpointAddr;
use serde::{Deserialize, Serialize};

use self::closest_nodes::select_secure;
use self::dht_size::DhtSizeEstimator;
use self::id::{ID_LEN, Id};
use self::query::{ClosestNode, Query};
use self::routing::{
    BUCKET_COUNT, BUCKET_SIZE, RoutingChange, RoutingEntry, RoutingSnapshot, RoutingTable,
};

pub use self::query::{QueryId, RequestId};
pub use self::routing::DEFAULT_STALE_TIMEOUT;

/// Default number of requests a query may have in flight per node.
pub const DEFAULT_ALPHA: usize = 3;
/// Default deadline for an outbound request after it has been sent.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Confirmed failures before a routed peer is removed from the routing table.
pub const FAILURE_THRESHOLD: u32 = 2;

/// Default interval between automatic routing-table refresh queries.
pub const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Default interval between liveness sweeps of the routing table.
pub const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Default minimum age before a routed node is probed during maintenance.
pub const DEFAULT_PING_BACKOFF: Duration = Duration::from_secs(10);

/// Time thresholds for periodic routing-table maintenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceConfig {
    pub refresh_interval: Duration,
    pub ping_interval: Duration,
    pub stale_timeout: Duration,
    pub ping_backoff: Duration,
}

impl Default for MaintenanceConfig {
    fn default() -> Self {
        Self {
            refresh_interval: DEFAULT_REFRESH_INTERVAL,
            ping_interval: DEFAULT_PING_INTERVAL,
            stale_timeout: DEFAULT_STALE_TIMEOUT,
            ping_backoff: DEFAULT_PING_BACKOFF,
        }
    }
}

impl MaintenanceConfig {
    fn validate(&self) {
        assert!(
            !self.refresh_interval.is_zero(),
            "refresh interval must be positive"
        );
        assert!(
            !self.ping_interval.is_zero(),
            "ping interval must be positive"
        );
        assert!(
            !self.stale_timeout.is_zero(),
            "stale timeout must be positive"
        );
    }
}

/// Payload of one authenticated request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestKind {
    /// Ask a peer to confirm it is alive.
    Ping,
    /// Ask `peer` for up to K nodes near `target`.
    FindNode { target: Id },
}

/// Payload of one response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponseKind {
    /// Confirm liveness.
    Ping,
    /// Return unverified contact hints for a [`RequestKind::FindNode`].
    FindNode { contacts: Vec<EndpointAddr> },
}

fn response_matches(request: &RequestKind, response: &ResponseKind) -> bool {
    matches!(
        (request, response),
        (RequestKind::Ping, ResponseKind::Ping)
            | (RequestKind::FindNode { .. }, ResponseKind::FindNode { .. })
    )
}

/// A local identifier for an outbound connection attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DialId(u64);

impl DialId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A local identifier for a core-owned timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TimerId(u64);

impl TimerId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A local identifier for a confirmed peer session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(u64);

impl SessionId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Local intent submitted to a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Ask the transport to establish a confirmed session with `peer`.
    Connect { peer: EndpointAddr },
    /// Search for the closest nodes to an arbitrary target, starting from the
    /// node's current routing table.
    FindNode { target: Id },
    /// Join the network through the supplied seed contacts.
    ///
    /// The node searches toward its own ID, confirming each returned contact
    /// through a real session before admitting it to routing. The seeds are
    /// retained for automatic re-bootstrap when the routing table becomes
    /// empty.
    Bootstrap { seeds: Vec<EndpointAddr> },
    /// Run any routing maintenance due at the current time.
    ///
    /// An actor calls this periodically. Core decides whether a refresh query
    /// or liveness sweep is due, and schedules the resulting query, dials,
    /// requests, and timers through ordinary effects.
    Maintain,
}

/// Authenticated facts and completions delivered by the environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Observation {
    /// Result of an earlier [`Effect::Dial`].
    DialFinished { dial: DialId, result: DialResult },
    /// A transport accepted an inbound QUIC handshake.
    ///
    /// This notification is only emitted after handshake confirmation. The
    /// endpoint ID comes from the authenticated transport, not from a claim in
    /// a message payload.
    InboundSessionConfirmed { peer: EndpointAddr },
    /// A read-only request arrived on a confirmed session.
    RequestReceived {
        request: RequestId,
        from: EndpointAddr,
        kind: RequestKind,
    },
    /// The answer to an earlier [`Effect::SendRequest`], received on a confirmed
    /// session with `from`.
    ResponseReceived {
        request: RequestId,
        from: EndpointAddr,
        kind: ResponseKind,
    },
    /// A core-owned timer reached its scheduled time.
    TimerFired { timer: TimerId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DialResult {
    Connected,
    Failed,
}

/// Everything that can make a core transition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    Command(Command),
    Observation(Observation),
}

/// Effects emitted for the environment to execute.
///
/// Effects do not happen inside the core. The environment reports their
/// eventual result as an [`Observation`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Dial {
        dial: DialId,
        peer: EndpointAddr,
    },
    CancelDial {
        dial: DialId,
    },
    ScheduleTimer {
        timer: TimerId,
        at: Duration,
    },
    CancelTimer {
        timer: TimerId,
    },
    /// Send a request to `to`.
    SendRequest {
        request: RequestId,
        to: EndpointAddr,
        kind: RequestKind,
    },
    /// Answer an authenticated request.
    SendResponse {
        request: RequestId,
        to: EndpointAddr,
        kind: ResponseKind,
    },
}

/// Semantic explanation of a transition.
///
/// Reasons use structured values rather than display strings so simulations
/// can filter, color, and aggregate them without parsing text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    DialStarted {
        dial: DialId,
        peer: EndpointAddr,
    },
    DialFailed {
        dial: DialId,
        peer: EndpointAddr,
    },
    DialTimedOut {
        dial: DialId,
        peer: EndpointAddr,
    },
    SessionEstablished {
        session: SessionId,
        peer: EndpointAddr,
        origin: SessionOrigin,
    },
    SessionRefreshed {
        session: SessionId,
        peer: EndpointAddr,
        origin: SessionOrigin,
    },
    Routing(RoutingChange),
    QueryStarted {
        query: QueryId,
        target: Id,
        seeds: usize,
    },
    BucketRefreshStarted {
        bucket: u8,
        query: QueryId,
        target: Id,
    },
    RequestStarted {
        request: RequestId,
        peer: Id,
        kind: RequestKind,
    },
    RequestAnswered {
        request: RequestId,
        from: Id,
        kind: RequestKind,
        contacts: usize,
    },
    RequestCompleted {
        request: RequestId,
        from: Id,
        kind: RequestKind,
        contacts: usize,
    },
    RequestTimedOut {
        query: Option<QueryId>,
        request: RequestId,
        peer: Id,
    },
    RequestIgnored {
        request: RequestId,
        from: Id,
        reason: RequestIgnoreReason,
    },
    QueryCompleted {
        query: QueryId,
        target: Id,
        closest: Vec<ClosestNode>,
    },
    StaleObservationIgnored {
        observation: StaleObservation,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionOrigin {
    Inbound,
    Outbound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestIgnoreReason {
    NotInFlight,
    PeerMismatch,
    KindMismatch,
    NoConfirmedSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StaleObservation {
    DialResult(DialId),
    Timer(TimerId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    pub decisions: Vec<Decision>,
}

/// A confirmed session recorded by the core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    peer: EndpointAddr,
    established_at: Duration,
    origin: SessionOrigin,
}

impl Session {
    pub fn peer(&self) -> &EndpointAddr {
        &self.peer
    }

    pub fn established_at(&self) -> Duration {
        self.established_at
    }

    pub fn origin(&self) -> SessionOrigin {
        self.origin
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PendingDial {
    peer: EndpointAddr,
    timeout_timer: TimerId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum RequestOwner {
    Query(QueryId),
    Probe,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PendingRequest {
    peer: Id,
    kind: RequestKind,
    owner: RequestOwner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum TimerPurpose {
    DialTimeout(DialId),
    RequestTimeout { request: RequestId },
}

/// A confirmed newcomer waiting for a full bucket's oldest entry to answer a
/// liveness probe. Only one pending candidate is retained per bucket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PendingReplacement {
    candidate: Id,
    victim: Id,
}

/// Serializable point-in-time view of a core for trace inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreSnapshot {
    pub identity: Id,
    pub revision: u64,
    pub alpha: usize,
    pub dials: Vec<DialSnapshot>,
    pub sessions: Vec<SessionSnapshot>,
    pub routing: RoutingSnapshot,
    pub queries: Vec<QuerySnapshot>,
    /// Conservative secure-selection radius E[D_k], when the size estimator
    /// has trusted observations from enough distinct targets.
    pub secure_radius: Option<u128>,
    /// Robust median DHT size estimate from observed lookup distances.
    pub dht_size_estimate: Option<u64>,
    /// Relative standard deviation of the DHT size estimate in basis points.
    pub dht_size_std_dev_bps: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialSnapshot {
    pub dial: DialId,
    pub peer: EndpointAddr,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session: SessionId,
    pub peer: EndpointAddr,
    pub established_at: Duration,
    pub origin: SessionOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuerySnapshot {
    pub query: QueryId,
    pub target: Id,
    pub candidates: Vec<Id>,
    pub requested: Vec<Id>,
    pub in_flight: Vec<RequestId>,
    pub in_flight_peers: Vec<Id>,
    pub failed: Vec<Id>,
    pub dialing: Vec<Id>,
}

/// Per-node protocol state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Core {
    identity: Id,
    connect_timeout: Duration,
    request_timeout: Duration,
    maintenance: MaintenanceConfig,
    revision: u64,
    next_dial: u64,
    next_timer: u64,
    next_session: u64,
    next_request: u64,
    next_query: u64,
    dials: BTreeMap<DialId, PendingDial>,
    timers: BTreeMap<TimerId, TimerPurpose>,
    request_timers: BTreeMap<RequestId, TimerId>,
    requests: BTreeMap<RequestId, PendingRequest>,
    sessions: BTreeMap<SessionId, Session>,
    sessions_by_peer: BTreeMap<Id, SessionId>,
    /// Transport hints keyed by node ID. Membership here is not routing or
    /// trust admission.
    contacts: BTreeMap<Id, EndpointAddr>,
    /// Seed identities retained for automatic re-bootstrap.
    bootstrap: Vec<Id>,
    last_refresh: Duration,
    last_ping: Duration,
    /// Last time each non-empty bucket was refreshed or changed by an
    /// insertion/replacement. Ordinary ping responses do not reset this, so
    /// eager liveness sweeps cannot starve bucket refresh.
    bucket_refresh_at: Vec<Duration>,
    /// Active bucket-refresh queries keyed by query ID.
    bucket_refresh_queries: BTreeMap<QueryId, u8>,
    /// Monotonic entropy counter for deterministic bucket-refresh targets.
    refresh_nonce: u64,
    routing: RoutingTable,
    failures: BTreeMap<Id, u32>,
    /// Bounded one-candidate-per-bucket replacement state for full buckets.
    pending_replacements: BTreeMap<u8, PendingReplacement>,
    alpha: usize,
    queries: BTreeMap<QueryId, Query>,
    size_estimator: DhtSizeEstimator,
}

impl Core {
    pub fn new(identity: Id, connect_timeout: Duration) -> Self {
        Self::with_config(
            identity,
            connect_timeout,
            DEFAULT_REQUEST_TIMEOUT,
            BUCKET_SIZE,
            DEFAULT_ALPHA,
        )
    }

    /// Create a core with explicit query limits, timeouts, and maintenance
    /// intervals.
    pub fn with_maintenance(
        identity: Id,
        connect_timeout: Duration,
        request_timeout: Duration,
        k: usize,
        alpha: usize,
        maintenance: MaintenanceConfig,
    ) -> Self {
        assert!(alpha > 0, "alpha must be positive");
        assert!(k > 0, "K must be positive");
        assert!(
            !request_timeout.is_zero(),
            "request timeout must be positive"
        );
        maintenance.validate();
        Self {
            identity,
            connect_timeout,
            request_timeout,
            maintenance,
            revision: 0,
            next_dial: 1,
            next_timer: 1,
            next_session: 1,
            next_request: 1,
            next_query: 1,
            dials: BTreeMap::new(),
            timers: BTreeMap::new(),
            request_timers: BTreeMap::new(),
            requests: BTreeMap::new(),
            sessions: BTreeMap::new(),
            sessions_by_peer: BTreeMap::new(),
            contacts: BTreeMap::new(),
            bootstrap: Vec::new(),
            last_refresh: Duration::ZERO,
            last_ping: Duration::ZERO,
            bucket_refresh_at: vec![Duration::ZERO; BUCKET_COUNT],
            bucket_refresh_queries: BTreeMap::new(),
            refresh_nonce: 0,
            routing: RoutingTable::with_k(identity, k),
            failures: BTreeMap::new(),
            pending_replacements: BTreeMap::new(),
            alpha,
            queries: BTreeMap::new(),
            size_estimator: DhtSizeEstimator::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_params(
        identity: Id,
        connect_timeout: Duration,
        k: usize,
        alpha: usize,
    ) -> Self {
        Self::with_config(identity, connect_timeout, DEFAULT_REQUEST_TIMEOUT, k, alpha)
    }

    pub(crate) fn with_config(
        identity: Id,
        connect_timeout: Duration,
        request_timeout: Duration,
        k: usize,
        alpha: usize,
    ) -> Self {
        Self::with_maintenance(
            identity,
            connect_timeout,
            request_timeout,
            k,
            alpha,
            MaintenanceConfig::default(),
        )
    }

    pub fn identity(&self) -> Id {
        self.identity
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn has_active_queries(&self) -> bool {
        !self.queries.is_empty()
    }

    pub(crate) fn query_selection_radius(&self) -> u128 {
        self.size_estimator.estimated_radius()
    }

    pub fn routing(&self) -> &RoutingTable {
        &self.routing
    }

    pub(crate) fn alpha(&self) -> usize {
        self.alpha
    }

    pub(crate) fn queries(&self) -> impl Iterator<Item = (QueryId, &Query)> {
        self.queries.iter().map(|(&id, query)| (id, query))
    }

    /// Cheap incremental session sanity check for per-step invariants.
    pub(crate) fn session_invariants_fast(&self) -> (bool, bool) {
        let no_self = !self.sessions_by_peer.contains_key(&self.identity);
        let one_per_peer = self.sessions.len() == self.sessions_by_peer.len();
        (no_self, one_per_peer)
    }

    pub(crate) fn retain_routes(&mut self, keep: impl FnMut(Id) -> bool) {
        self.routing.retain_entries(keep);
    }

    pub fn contact(&self, id: Id) -> Option<&EndpointAddr> {
        self.contacts.get(&id)
    }

    pub fn dial(&self, id: DialId) -> Option<&EndpointAddr> {
        self.dials.get(&id).map(|dial| &dial.peer)
    }

    pub fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions.get(&id)
    }

    pub fn sessions(&self) -> impl Iterator<Item = (SessionId, &Session)> {
        self.sessions.iter().map(|(&id, session)| (id, session))
    }

    pub fn snapshot(&self) -> CoreSnapshot {
        // TODO: rethink all this and see what is worth caching
        let (secure_radius, dht_size_estimate, dht_size_std_dev_bps) = if self
            .size_estimator
            .is_empty()
        {
            (None, None, None)
        } else {
            (
                Some(self.size_estimator.estimated_radius()),
                Some(
                    self.size_estimator
                        .dht_size_estimate(self.routing.k())
                        .round() as u64,
                ),
                Some((self.size_estimator.dht_size_relative_std_dev() * 10_000.0).round() as u64),
            )
        };
        CoreSnapshot {
            identity: self.identity,
            revision: self.revision,
            alpha: self.alpha,
            secure_radius,
            dht_size_estimate,
            dht_size_std_dev_bps,
            dials: self
                .dials
                .iter()
                .map(|(&dial, pending)| DialSnapshot {
                    dial,
                    peer: pending.peer.clone(),
                })
                .collect(),
            sessions: self
                .sessions
                .iter()
                .map(|(&session, value)| SessionSnapshot {
                    session,
                    peer: value.peer.clone(),
                    established_at: value.established_at,
                    origin: value.origin,
                })
                .collect(),
            routing: self.routing.snapshot(),
            queries: self
                .queries
                .iter()
                .map(|(&query, value)| QuerySnapshot {
                    query,
                    target: value.target(),
                    candidates: value.candidates().iter().copied().collect(),
                    requested: value.requested().iter().copied().collect(),
                    in_flight: value.in_flight().keys().copied().collect(),
                    in_flight_peers: value.in_flight().values().copied().collect(),
                    failed: value.failed().iter().copied().collect(),
                    dialing: value.dialing().iter().copied().collect(),
                })
                .collect(),
        }
    }

    /// Advance the state machine by one event.
    ///
    /// The result depends only on the current state, `at`, and `input`.
    pub fn step(&mut self, at: Duration, input: Input) -> Outcome {
        self.revision += 1;
        let mut outcome = Outcome {
            effects: Vec::new(),
            decisions: Vec::new(),
        };

        match input {
            Input::Command(command) => self.handle_command(at, command, &mut outcome),
            Input::Observation(observation) => {
                self.handle_observation(at, observation, &mut outcome)
            }
        }
        self.pump_queries(at, &mut outcome);

        outcome
    }

    fn handle_command(&mut self, at: Duration, command: Command, outcome: &mut Outcome) {
        match command {
            Command::Connect { peer } => self.begin_dial(peer, at, outcome),
            Command::FindNode { target } => {
                let initial = self.routing.ids().collect();
                self.start_query(target, initial, outcome);
            }
            Command::Bootstrap { seeds } => {
                let target = Id::from(self.identity);
                let mut initial = Vec::new();
                let mut bootstrap = Vec::new();
                for seed in seeds {
                    let seed_id: Id = seed.id.into();
                    if seed_id == self.identity {
                        continue;
                    }
                    self.contacts.entry(seed_id).or_insert_with(|| seed.clone());
                    if !bootstrap.contains(&seed_id) {
                        bootstrap.push(seed_id);
                    }
                    if !initial.contains(&seed_id) {
                        initial.push(seed_id);
                    }
                }
                self.bootstrap = bootstrap;
                self.last_refresh = at;
                self.start_query(target, initial, outcome);
            }
            Command::Maintain => self.maintain(at, outcome),
        }
    }

    fn maintain(&mut self, at: Duration, outcome: &mut Outcome) {
        if at.saturating_sub(self.last_ping) >= self.maintenance.ping_interval {
            self.last_ping = at;
            self.ping_and_purge(at, outcome);
        }

        if self.routing.is_empty()
            || at.saturating_sub(self.last_refresh) >= self.maintenance.refresh_interval
        {
            self.last_refresh = at;
            self.populate(outcome);
        }

        self.refresh_stale_buckets(at, outcome);
    }

    fn refresh_stale_buckets(&mut self, at: Duration, outcome: &mut Outcome) {
        let interval = self.maintenance.refresh_interval;
        let due: Vec<u8> = self
            .routing
            .non_empty_buckets()
            .filter(|&bucket| {
                at.saturating_sub(self.bucket_refresh_at[usize::from(bucket)]) >= interval
                    && !self
                        .bucket_refresh_queries
                        .values()
                        .any(|active| *active == bucket)
            })
            .collect();

        for bucket in due {
            let target = self.next_bucket_refresh_target(bucket);
            let initial: Vec<Id> = self
                .routing
                .closest(&target, self.routing.k())
                .into_iter()
                .map(|entry| entry.id())
                .collect();
            if initial.is_empty() {
                continue;
            }
            let query = self.start_query(target, initial, outcome);
            self.bucket_refresh_queries.insert(query, bucket);
            self.bucket_refresh_at[usize::from(bucket)] = at;
            outcome.decisions.push(Decision::BucketRefreshStarted {
                bucket,
                query,
                target,
            });
        }
    }

    fn next_bucket_refresh_target(&mut self, bucket: u8) -> Id {
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.identity.as_bytes());
        hasher.update(&[bucket]);
        hasher.update(&self.refresh_nonce.to_le_bytes());
        let digest = hasher.finalize();
        let material = *digest.as_bytes();
        self.refresh_nonce = self.refresh_nonce.wrapping_add(1);
        in_ring_bucket(&Id::from(self.identity), bucket, &material)
    }

    fn ping_and_purge(&mut self, at: Duration, outcome: &mut Outcome) {
        let probes: Vec<Id> = self
            .routing
            .entries()
            .filter(|entry| at.saturating_sub(entry.last_seen()) > self.maintenance.ping_backoff)
            .map(RoutingEntry::id)
            .collect();

        // Old entries are probed rather than purged by age. A responsive node
        // refreshes its timestamp; an unresponsive one is removed only through
        // request/dial failure handling (after a probe actually fails).
        for id in probes {
            if self
                .requests
                .values()
                .any(|request| request.owner == RequestOwner::Probe && request.peer == id)
            {
                continue;
            }
            self.start_probe(id, at, outcome);
        }
    }

    fn start_probe(&mut self, node: Id, at: Duration, outcome: &mut Outcome) {
        let Some(peer) = self.contacts.get(&node).cloned() else {
            return;
        };
        if !self.has_session(node) {
            if !self.has_pending_dial(node) {
                self.begin_dial(peer, at, outcome);
            }
            return;
        }
        let request = self.allocate_request();
        let kind = RequestKind::Ping;
        self.requests.insert(
            request,
            PendingRequest {
                peer: node,
                kind: kind.clone(),
                owner: RequestOwner::Probe,
            },
        );
        outcome.effects.push(Effect::SendRequest {
            request,
            to: peer,
            kind: kind.clone(),
        });
        self.schedule_request_timer(at, request, outcome);
        outcome.decisions.push(Decision::RequestStarted {
            request,
            peer: node,
            kind,
        });
    }

    fn populate(&mut self, outcome: &mut Outcome) {
        let target = Id::from(self.identity);
        if self.queries.values().any(|query| query.target() == target) {
            return;
        }

        let mut initial: Vec<Id> = self.routing.ids().collect();
        if initial.is_empty() || initial.len() < self.bootstrap.len() {
            for &seed in &self.bootstrap {
                if !initial.contains(&seed) {
                    initial.push(seed);
                }
            }
        }
        if initial.is_empty() {
            return;
        }

        self.start_query(target, initial, outcome);
    }

    fn start_query(
        &mut self,
        target: Id,
        initial: Vec<Id>,
        outcome: &mut Outcome,
    ) -> QueryId {
        let query_id = self.allocate_query();
        let mut query = Query::new(self.identity, target, self.routing.k(), self.alpha);
        if self.size_estimator.is_empty() && initial.len() >= self.routing.k() {
            let mut distances: Vec<u128> = initial
                .iter()
                .filter(|node| **node != self.identity)
                .map(|node| Id::from(*node).distance_to(&target))
                .collect();
            distances.sort_unstable();
            distances.truncate(self.routing.k());
            self.size_estimator.observe(&distances, self.routing.k());
        }
        for node in initial {
            query.add_candidate(node);
        }
        let seeds = query.candidates().len().saturating_sub(1);
        self.queries.insert(query_id, query);
        outcome.decisions.push(Decision::QueryStarted {
            query: query_id,
            target,
            seeds,
        });
        query_id
    }

    fn handle_observation(
        &mut self,
        at: Duration,
        observation: Observation,
        outcome: &mut Outcome,
    ) {
        match observation {
            Observation::DialFinished { dial, result } => match result {
                DialResult::Connected => {
                    let Some(pending) = self.dials.remove(&dial) else {
                        outcome.decisions.push(Decision::StaleObservationIgnored {
                            observation: StaleObservation::DialResult(dial),
                        });
                        return;
                    };

                    self.timers.remove(&pending.timeout_timer);
                    outcome.effects.push(Effect::CancelTimer {
                        timer: pending.timeout_timer,
                    });
                    self.dial_succeeded_queries(pending.peer.id.into());
                    self.establish_session(at, pending.peer, SessionOrigin::Outbound, outcome);
                }
                DialResult::Failed => {
                    let Some(pending) = self.dials.remove(&dial) else {
                        outcome.decisions.push(Decision::StaleObservationIgnored {
                            observation: StaleObservation::DialResult(dial),
                        });
                        return;
                    };

                    self.timers.remove(&pending.timeout_timer);
                    outcome.effects.push(Effect::CancelTimer {
                        timer: pending.timeout_timer,
                    });
                    // Another dial, an inbound session, or a query retry may
                    // already have connected this peer. A later failure of this
                    // particular dial must not fail queries or evict the peer.
                    if self.has_session(pending.peer.id.into()) {
                        self.dial_succeeded_queries(pending.peer.id.into());
                    } else if !self.has_pending_dial(pending.peer.id.into()) {
                        self.dial_failed_queries(pending.peer.id.into());
                        self.note_peer_failure(pending.peer.id.into(), at, outcome);
                    }
                    outcome.decisions.push(Decision::DialFailed {
                        dial,
                        peer: pending.peer,
                    });
                }
            },
            Observation::InboundSessionConfirmed { peer } => {
                self.establish_session(at, peer, SessionOrigin::Inbound, outcome);
            }
            Observation::RequestReceived {
                request,
                from,
                kind,
            } => {
                if !self.has_session(from.id.into()) {
                    outcome.decisions.push(Decision::RequestIgnored {
                        request,
                        from: from.id.into(),
                        reason: RequestIgnoreReason::NoConfirmedSession,
                    });
                    return;
                }
                self.update_confirmed_peer(&from);

                let (response, contacts) = match &kind {
                    RequestKind::Ping => (ResponseKind::Ping, 0),
                    RequestKind::FindNode { target } => {
                        let contacts = self.answer_contacts(target, from.id.into());
                        let count = contacts.len();
                        (ResponseKind::FindNode { contacts }, count)
                    }
                };
                outcome.effects.push(Effect::SendResponse {
                    request,
                    to: from.clone(),
                    kind: response,
                });
                outcome.decisions.push(Decision::RequestAnswered {
                    request,
                    from: from.id.into(),
                    kind,
                    contacts,
                });
                self.note_peer_success(from.id.into());
                self.offer_routed_node(from.id.into(), at, outcome);
            }
            Observation::ResponseReceived {
                request,
                from,
                kind,
            } => {
                self.handle_response(at, request, from, kind, outcome);
            }
            Observation::TimerFired { timer } => {
                let Some(purpose) = self.timers.remove(&timer) else {
                    outcome.decisions.push(Decision::StaleObservationIgnored {
                        observation: StaleObservation::Timer(timer),
                    });
                    return;
                };

                match purpose {
                    TimerPurpose::DialTimeout(dial) => {
                        let Some(pending) = self.dials.remove(&dial) else {
                            outcome.decisions.push(Decision::StaleObservationIgnored {
                                observation: StaleObservation::Timer(timer),
                            });
                            return;
                        };
                        if self.has_session(pending.peer.id.into()) {
                            self.dial_succeeded_queries(pending.peer.id.into());
                        } else if !self.has_pending_dial(pending.peer.id.into()) {
                            self.dial_failed_queries(pending.peer.id.into());
                            self.note_peer_failure(pending.peer.id.into(), at, outcome);
                        }
                        outcome.effects.push(Effect::CancelDial { dial });
                        outcome.decisions.push(Decision::DialTimedOut {
                            dial,
                            peer: pending.peer,
                        });
                    }
                    TimerPurpose::RequestTimeout { request } => {
                        self.request_timers.remove(&request);
                        let Some(pending) = self.requests.remove(&request) else {
                            outcome.decisions.push(Decision::StaleObservationIgnored {
                                observation: StaleObservation::Timer(timer),
                            });
                            return;
                        };
                        let owner = pending.owner;
                        let peer = match owner {
                            RequestOwner::Query(query) => self
                                .queries
                                .get_mut(&query)
                                .and_then(|state| state.timeout_request(request)),
                            RequestOwner::Probe => Some(pending.peer),
                        };
                        if let Some(peer) = peer {
                            self.note_peer_failure(peer, at, outcome);
                            outcome.decisions.push(Decision::RequestTimedOut {
                                query: match owner {
                                    RequestOwner::Query(query) => Some(query),
                                    RequestOwner::Probe => None,
                                },
                                request,
                                peer,
                            });
                        } else {
                            outcome.decisions.push(Decision::StaleObservationIgnored {
                                observation: StaleObservation::Timer(timer),
                            });
                        }
                    }
                }
            }
        }
    }

    fn handle_response(
        &mut self,
        at: Duration,
        request: RequestId,
        from: EndpointAddr,
        response: ResponseKind,
        outcome: &mut Outcome,
    ) {
        if !self.has_session(from.id.into()) {
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id.into(),
                reason: RequestIgnoreReason::NoConfirmedSession,
            });
            return;
        }
        self.update_confirmed_peer(&from);
        let Some(pending) = self.requests.get(&request) else {
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id.into(),
                reason: RequestIgnoreReason::NotInFlight,
            });
            return;
        };
        if pending.peer != Id::from(from.id) {
            // Do not remove the real in-flight request. Otherwise an unrelated
            // peer could guess a sequential ID and cancel a request to someone
            // else simply by sending a mismatched response.
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id.into(),
                reason: RequestIgnoreReason::PeerMismatch,
            });
            return;
        }
        if !response_matches(&pending.kind, &response) {
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id.into(),
                reason: RequestIgnoreReason::KindMismatch,
            });
            return;
        }
        let pending = self
            .requests
            .remove(&request)
            .expect("request was observed just above");

        self.cancel_request_timer(request, outcome);
        let (contacts, request_kind) = match response {
            ResponseKind::Ping => {
                debug_assert!(matches!(pending.owner, RequestOwner::Probe));
                (0, pending.kind)
            }
            ResponseKind::FindNode { contacts } => {
                let count = contacts.len();
                let mut discovered = Vec::with_capacity(count);
                for peer in contacts {
                    let peer_id: Id = peer.id.into();
                    if peer_id == self.identity {
                        continue;
                    }
                    self.contacts.entry(peer_id).or_insert_with(|| peer.clone());
                    discovered.push(peer_id);
                }
                let RequestOwner::Query(query_id) = pending.owner else {
                    debug_assert!(false, "only queries receive FindNode responses");
                    return;
                };
                let completed = self
                    .queries
                    .get_mut(&query_id)
                    .expect("query was found above")
                    .complete_request(request, pending.peer, &discovered);
                debug_assert_eq!(completed, Ok(pending.peer));
                (count, pending.kind)
            }
        };
        outcome.decisions.push(Decision::RequestCompleted {
            request,
            from: pending.peer,
            kind: request_kind,
            contacts,
        });
        self.note_peer_success(pending.peer);
        self.offer_routed_node(pending.peer, at, outcome);
    }

    fn establish_session(
        &mut self,
        at: Duration,
        peer: EndpointAddr,
        origin: SessionOrigin,
        outcome: &mut Outcome,
    ) {
        let peer_id: Id = peer.id.into();
        self.contacts.insert(peer_id, peer.clone());
        if let Some(&session) = self.sessions_by_peer.get(&peer_id) {
            let existing = self
                .sessions
                .get_mut(&session)
                .expect("session index points at a session");
            existing.peer = peer.clone();
            existing.established_at = at;
            existing.origin = origin;
            outcome.decisions.push(Decision::SessionRefreshed {
                session,
                peer: peer.clone(),
                origin,
            });
            self.note_peer_success(peer_id);
            self.offer_routed_node(peer_id, at, outcome);
            return;
        }

        let session = self.allocate_session();
        self.sessions.insert(
            session,
            Session {
                peer: peer.clone(),
                established_at: at,
                origin,
            },
        );
        self.sessions_by_peer.insert(peer_id, session);
        outcome.decisions.push(Decision::SessionEstablished {
            session,
            peer: peer.clone(),
            origin,
        });

        self.note_peer_success(peer_id);
        self.offer_routed_node(peer_id, at, outcome);
    }

    fn begin_dial(&mut self, peer: EndpointAddr, at: Duration, outcome: &mut Outcome) {
        let dial = self.allocate_dial();
        let timer = self.allocate_timer();
        let fire_at = at.saturating_add(self.connect_timeout);

        self.dials.insert(
            dial,
            PendingDial {
                peer: peer.clone(),
                timeout_timer: timer,
            },
        );
        self.timers.insert(timer, TimerPurpose::DialTimeout(dial));

        outcome.effects.push(Effect::Dial {
            dial,
            peer: peer.clone(),
        });
        outcome
            .effects
            .push(Effect::ScheduleTimer { timer, at: fire_at });
        outcome.decisions.push(Decision::DialStarted { dial, peer });
    }

    fn pump_queries(&mut self, at: Duration, outcome: &mut Outcome) {
        let ids: Vec<QueryId> = self.queries.keys().copied().collect();
        for query_id in ids {
            self.pump_query(query_id, at, outcome);
            let radius = self.query_selection_radius();
            let done = self
                .queries
                .get(&query_id)
                .is_some_and(|query| query.is_done_secure(radius));
            if done {
                self.bucket_refresh_queries.remove(&query_id);
                let query = self
                    .queries
                    .remove(&query_id)
                    .expect("query was observed just above");
                let closest = query.secure_closest(radius);
                let self_target = query.target() == Id::from(self.identity);
                let distances: Vec<u128> = query
                    .closest()
                    .into_iter()
                    .filter(|node| !(self_target && node.id == self.identity))
                    .map(|node| node.distance)
                    .collect();
                self.size_estimator.observe(&distances, query.k());
                outcome.decisions.push(Decision::QueryCompleted {
                    query: query_id,
                    target: query.target(),
                    closest,
                });
            }
        }
    }

    fn pump_query(&mut self, query_id: QueryId, at: Duration, outcome: &mut Outcome) {
        loop {
            let Some(query) = self.queries.get(&query_id) else {
                return;
            };
            if query.available_slots() == 0 {
                return;
            }
            let radius = self.query_selection_radius();
            let Some(node) = query.secure_next_candidate(radius) else {
                return;
            };
            let target = query.target();
            let Some(peer) = self.contacts.get(&node).cloned() else {
                self.queries
                    .get_mut(&query_id)
                    .expect("query exists")
                    .mark_failed(node);
                continue;
            };

            if self.has_session(node) {
                let request = self.allocate_request();
                let kind = RequestKind::FindNode { target };
                self.queries
                    .get_mut(&query_id)
                    .expect("query exists")
                    .start_request(request, node);
                self.requests.insert(
                    request,
                    PendingRequest {
                        peer: node,
                        kind: kind.clone(),
                        owner: RequestOwner::Query(query_id),
                    },
                );
                outcome.effects.push(Effect::SendRequest {
                    request,
                    to: peer,
                    kind: kind.clone(),
                });
                self.schedule_request_timer(at, request, outcome);
                outcome.decisions.push(Decision::RequestStarted {
                    request,
                    peer: node,
                    kind,
                });
            } else {
                self.queries
                    .get_mut(&query_id)
                    .expect("query exists")
                    .begin_dial(node);
                self.begin_dial(peer, at, outcome);
            }
        }
    }

    fn schedule_request_timer(&mut self, at: Duration, request: RequestId, outcome: &mut Outcome) {
        let timer = self.allocate_timer();
        self.timers
            .insert(timer, TimerPurpose::RequestTimeout { request });
        self.request_timers.insert(request, timer);
        outcome.effects.push(Effect::ScheduleTimer {
            timer,
            at: at.saturating_add(self.request_timeout),
        });
    }

    fn cancel_request_timer(&mut self, request: RequestId, outcome: &mut Outcome) {
        let Some(timer) = self.request_timers.remove(&request) else {
            return;
        };
        if self.timers.remove(&timer).is_some() {
            outcome.effects.push(Effect::CancelTimer { timer });
        }
    }

    fn answer_contacts(&self, target: &Id, requester: Id) -> Vec<EndpointAddr> {
        // Exclude the requester before applying K, otherwise a requester that
        // ranks in the responder's closest K silently receives only K - 1
        // contacts even when more routed peers are available.
        select_secure(
            self.routing
                .entries()
                .filter(|entry| entry.id() != requester)
                .map(|entry| (Id::from(entry.id()).distance_to(target), entry.id())),
            self.routing.k(),
            self.query_selection_radius(),
        )
        .into_iter()
        .filter_map(|(_, id)| self.contacts.get(&id).cloned())
        .collect()
    }

    fn has_pending_dial(&self, id: Id) -> bool {
        self.dials.values().any(|pending| Id::from(pending.peer.id) == id)
    }

    /// Refresh the transport endpoint from a confirmed peer interaction.
    ///
    /// Hints for a peer are unauthenticated, but a request or response on a
    /// confirmed session comes from that peer's current endpoint. Keep the
    /// stored contact and session address in sync so later sends do not target
    /// an old address after transport migration.
    fn update_confirmed_peer(&mut self, peer: &EndpointAddr) {
        let peer_id: Id = peer.id.into();
        self.contacts.insert(peer_id, peer.clone());
        if let Some(&session_id) = self.sessions_by_peer.get(&peer_id)
            && let Some(session) = self.sessions.get_mut(&session_id)
        {
            session.peer = peer.clone();
        }
    }

    fn dial_succeeded_queries(&mut self, id: Id) {
        for query in self.queries.values_mut() {
            query.dial_succeeded(id);
        }
    }

    fn dial_failed_queries(&mut self, id: Id) {
        for query in self.queries.values_mut() {
            query.dial_failed(id);
        }
    }

    fn offer_routed_node(&mut self, id: Id, at: Duration, outcome: &mut Outcome) {
        let change = self.routing.insert(id, at);
        match change {
            RoutingChange::BucketFull { id, bucket } => {
                self.record_routing(at, change, outcome);
                self.queue_replacement(id, bucket, at, outcome);
            }
            change => self.record_routing(at, change, outcome),
        }
    }

    fn queue_replacement(
        &mut self,
        candidate: Id,
        bucket: u8,
        at: Duration,
        outcome: &mut Outcome,
    ) {
        let Some(victim) = self.routing.oldest_in_bucket(usize::from(bucket)) else {
            return;
        };
        let probe_in_flight = self
            .requests
            .values()
            .any(|request| request.owner == RequestOwner::Probe && request.peer == victim);
        self.pending_replacements
            .insert(bucket, PendingReplacement { candidate, victim });
        if !probe_in_flight {
            self.start_probe(victim, at, outcome);
        }
    }

    fn note_peer_success(&mut self, id: Id) {
        self.failures.remove(&id);
        // Any authenticated interaction proves this entry is alive, so a
        // pending replacement of it can be discarded.
        self.pending_replacements
            .retain(|_, pending| pending.victim != id);
    }

    fn note_peer_failure(&mut self, id: Id, at: Duration, outcome: &mut Outcome) {
        if self.routing.get(id).is_none() {
            return;
        }
        // If a newcomer is waiting for this victim's probe, a failed request
        // or dial is the confirmed liveness failure that permits replacement.
        if self.try_replace_pending_victim(id, at, outcome) {
            return;
        }
        let failures = self.failures.entry(id).or_insert(0);
        *failures += 1;
        if *failures < FAILURE_THRESHOLD {
            return;
        }
        self.evict_route(id, at, outcome);
    }

    fn evict_route(&mut self, id: Id, at: Duration, outcome: &mut Outcome) {
        let Some(bucket) = self.routing.bucket_index(id) else {
            return;
        };
        if self.routing.remove(id).is_some() {
            let bucket = u8::try_from(bucket).expect("bucket index is below 256");
            self.record_routing(at, RoutingChange::Removed { id, bucket }, outcome);
            self.promote_pending(bucket, at, outcome);
        }
    }

    fn try_replace_pending_victim(
        &mut self,
        victim: Id,
        at: Duration,
        outcome: &mut Outcome,
    ) -> bool {
        let Some((&bucket, pending)) = self
            .pending_replacements
            .iter()
            .find(|(_, pending)| pending.victim == victim)
        else {
            return false;
        };
        let pending = pending.clone();
        if self.routing.get(victim).is_none() {
            self.pending_replacements.remove(&bucket);
            self.promote_pending(bucket, at, outcome);
            return true;
        }
        if let Some(change) = self.routing.replace(victim, pending.candidate, at) {
            self.pending_replacements.remove(&bucket);
            self.failures.remove(&pending.candidate);
            self.record_routing(at, change, outcome);
            return true;
        }
        false
    }

    fn promote_pending(&mut self, bucket: u8, at: Duration, outcome: &mut Outcome) {
        let Some(pending) = self.pending_replacements.get(&bucket).cloned() else {
            return;
        };
        if self.routing.get(pending.candidate).is_some() {
            self.pending_replacements.remove(&bucket);
            return;
        }
        let change = self.routing.insert(pending.candidate, at);
        match change {
            RoutingChange::Inserted { .. } | RoutingChange::Refreshed { .. } => {
                self.pending_replacements.remove(&bucket);
                self.failures.remove(&pending.candidate);
                self.record_routing(at, change, outcome);
            }
            RoutingChange::BucketFull { .. } => {
                if let Some(victim) = self.routing.oldest_in_bucket(usize::from(bucket))
                    && let Some(existing) = self.pending_replacements.get_mut(&bucket)
                {
                    existing.victim = victim;
                }
            }
            _ => {}
        }
    }

    fn record_routing(&mut self, at: Duration, change: RoutingChange, outcome: &mut Outcome) {
        match change {
            RoutingChange::Inserted { bucket, .. } | RoutingChange::Replaced { bucket, .. } => {
                let index = usize::from(bucket);
                self.bucket_refresh_at[index] = self.bucket_refresh_at[index].max(at);
            }
            _ => {}
        }
        if let RoutingChange::Inserted { id, .. } | RoutingChange::Refreshed { id, .. } = change {
            self.pending_replacements
                .retain(|_, pending| pending.candidate != id);
        }
        if let RoutingChange::Removed { id, .. } | RoutingChange::Replaced { evicted: id, .. } =
            change
        {
            self.failures.remove(&id);
        }
        outcome.decisions.push(Decision::Routing(change));
    }

    fn has_session(&self, id: Id) -> bool {
        self.sessions_by_peer.contains_key(&id)
    }

    fn allocate_dial(&mut self) -> DialId {
        let id = DialId(self.next_dial);
        self.next_dial += 1;
        id
    }

    fn allocate_timer(&mut self) -> TimerId {
        let id = TimerId(self.next_timer);
        self.next_timer += 1;
        id
    }

    fn allocate_session(&mut self) -> SessionId {
        let id = SessionId(self.next_session);
        self.next_session += 1;
        id
    }

    fn allocate_request(&mut self) -> RequestId {
        let id = RequestId::new(self.next_request);
        self.next_request += 1;
        id
    }

    fn allocate_query(&mut self) -> QueryId {
        let id = QueryId::new(self.next_query);
        self.next_query += 1;
        id
    }
}

/// Construct a deterministic ID in the ring-distance bucket `bucket` relative
/// to `local`.
///
/// The bucket begins at distance `2^(255 - bucket)` (or the antipode for bucket
/// 0) and spans the same width again. `material` supplies the random value
/// normalized into that interval, which is subtracted from `local`.
fn in_ring_bucket(local: &Id, bucket: u8, material: &[u8; ID_LEN]) -> Id {
    let mut offset = *material;
    if bucket == 0 {
        offset.fill(0);
        offset[0] = 0x80;
        return *local - Id::from_bytes(offset);
    }

    let byte_index = usize::from(bucket / 8);
    let bit_index = bucket % 8;
    offset[..byte_index].fill(0);
    let leading_bit = 1u8 << (7 - bit_index);
    offset[byte_index] = leading_bit | (offset[byte_index] & (leading_bit - 1));

    *local - Id::from_bytes(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    #[test]
    fn bucket_targets_land_in_requested_buckets() {
        let local = Id::from_bytes([0x11; ID_LEN]);
        let material = [0xa7; ID_LEN];
        let table = RoutingTable::new(local);
        for bucket in 0..=u8::MAX {
            let target = in_ring_bucket(&local, bucket, &material);
            assert_eq!(
                table.bucket_index(target),
                Some(usize::from(bucket)),
                "bucket {bucket}"
            );
        }
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn identity(byte: u8) -> Id {
        SecretKey::from_bytes(&[byte; 32]).public().into()
    }

    fn config_core(
        identity: Id,
        connect_timeout: u64,
        request_timeout: u64,
        k: usize,
        alpha: usize,
    ) -> Core {
        Core::with_config(identity, ms(connect_timeout), ms(request_timeout), k, alpha)
    }

    fn params_core(identity: Id, connect_timeout: u64, k: usize, alpha: usize) -> Core {
        Core::with_params(identity, ms(connect_timeout), k, alpha)
    }

    fn maintenance_core(
        identity: Id,
        connect_timeout: u64,
        request_timeout: u64,
        k: usize,
        alpha: usize,
        maintenance: MaintenanceConfig,
    ) -> Core {
        Core::with_maintenance(
            identity,
            ms(connect_timeout),
            ms(request_timeout),
            k,
            alpha,
            maintenance,
        )
    }

    fn peer(byte: u8) -> EndpointAddr {
        EndpointAddr::new(identity(byte).into())
    }

    #[test]
    fn connect_schedules_dial_and_timeout_then_establishes_session() {
        let mut core = Core::new(identity(0x01), ms(30));
        let peer = peer(0x02);

        let outcome = core.step(
            ms(100),
            Input::Command(Command::Connect { peer: peer.clone() }),
        );
        assert_eq!(
            outcome.effects,
            vec![
                Effect::Dial {
                    dial: DialId(1),
                    peer: peer.clone()
                },
                Effect::ScheduleTimer {
                    timer: TimerId(1),
                    at: ms(130)
                },
            ]
        );
        assert!(core.dial(DialId(1)).is_some());

        let outcome = core.step(
            ms(120),
            Input::Observation(Observation::DialFinished {
                dial: DialId(1),
                result: DialResult::Connected,
            }),
        );
        assert_eq!(
            outcome.effects,
            vec![Effect::CancelTimer { timer: TimerId(1) }]
        );
        assert!(core.dial(DialId(1)).is_none());
        assert_eq!(
            outcome.decisions[1],
            Decision::Routing(RoutingChange::Inserted {
                id: peer.id.into(),
                bucket: core.routing().bucket_index(peer.id.into()).unwrap() as u8,
            })
        );

        let (session_id, session) = core.sessions().next().unwrap();
        assert_eq!(session_id, SessionId(1));
        assert_eq!(session.peer(), &peer);
        assert_eq!(session.established_at(), ms(120));
        assert_eq!(session.origin(), SessionOrigin::Outbound);
        assert!(core.routing().get(peer.id.into()).is_some());

        let outcome = core.step(
            ms(130),
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );
        assert!(outcome.effects.is_empty());
        assert_eq!(
            outcome.decisions,
            vec![Decision::StaleObservationIgnored {
                observation: StaleObservation::Timer(TimerId(1))
            }]
        );
        assert_eq!(core.sessions().count(), 1);
    }

    #[test]
    fn timeout_cancels_dial_and_ignores_late_result() {
        let mut core = Core::new(identity(0x01), ms(10));
        let peer = peer(0x02);

        core.step(
            ms(5),
            Input::Command(Command::Connect { peer: peer.clone() }),
        );
        let outcome = core.step(
            ms(15),
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );

        assert_eq!(
            outcome.effects,
            vec![Effect::CancelDial { dial: DialId(1) }]
        );
        assert_eq!(
            outcome.decisions,
            vec![Decision::DialTimedOut {
                dial: DialId(1),
                peer: peer.clone()
            }]
        );
        assert!(core.dial(DialId(1)).is_none());

        let outcome = core.step(
            ms(16),
            Input::Observation(Observation::DialFinished {
                dial: DialId(1),
                result: DialResult::Connected,
            }),
        );
        assert!(outcome.effects.is_empty());
        assert_eq!(
            outcome.decisions,
            vec![Decision::StaleObservationIgnored {
                observation: StaleObservation::DialResult(DialId(1))
            }]
        );
        assert_eq!(core.sessions().count(), 0);
        assert!(core.routing().is_empty());
    }

    #[test]
    fn failed_dial_cancels_timeout() {
        let mut core = Core::new(identity(0x01), ms(10));
        core.step(ms(0), Input::Command(Command::Connect { peer: peer(0x02) }));
        let outcome = core.step(
            ms(3),
            Input::Observation(Observation::DialFinished {
                dial: DialId(1),
                result: DialResult::Failed,
            }),
        );

        assert_eq!(
            outcome.effects,
            vec![Effect::CancelTimer { timer: TimerId(1) }]
        );
        assert_eq!(core.sessions().count(), 0);
        assert!(core.routing().is_empty());
        assert!(core.dial(DialId(1)).is_none());
    }

    #[test]
    fn confirmed_inbound_session_is_routed_and_has_a_contact() {
        let mut core = Core::new(identity(0x01), ms(10));
        let peer = peer(0x03);

        let outcome = core.step(
            ms(40),
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
        );
        assert!(outcome.effects.is_empty());
        assert_eq!(
            outcome.decisions[0],
            Decision::SessionEstablished {
                session: SessionId(1),
                peer: peer.clone(),
                origin: SessionOrigin::Inbound,
            }
        );
        assert!(matches!(
            outcome.decisions[1],
            Decision::Routing(RoutingChange::Inserted { id, .. }) if id == Id::from(peer.id)
        ));

        let snapshot = core.snapshot();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.routing.node_count, 1);
        assert_eq!(core.contact(peer.id.into()), Some(&peer));
    }

    #[test]
    fn returned_contacts_are_dialed_but_not_routed_until_confirmed() {
        let mut core = Core::new(identity(0x01), ms(10));
        let provider = peer(0x02);
        let candidate = peer(0x03);

        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: provider.clone(),
            }),
        );
        let started = core.step(
            ms(1),
            Input::Command(Command::Bootstrap {
                seeds: vec![provider.clone()],
            }),
        );
        let started_query = started.effects.iter().find_map(|effect| match effect {
            Effect::SendRequest { request, to, .. } => Some((*request, Id::from(to.id))),
            _ => None,
        });
        assert_eq!(started_query, Some((RequestId::new(1), Id::from(provider.id))));
        assert!(
            started
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::ScheduleTimer { .. }))
        );

        let bootstrap_query = core.step(
            ms(2),
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: provider.clone(),
                kind: ResponseKind::FindNode {
                    contacts: vec![candidate.clone()],
                },
            }),
        );

        assert_eq!(core.contact(candidate.id.into()), Some(&candidate));
        assert!(core.routing().get(candidate.id.into()).is_none());
        assert!(bootstrap_query.effects.iter().any(|effect| matches!(
            effect,
            Effect::Dial { peer, .. } if peer.id == candidate.id
        )));
        assert!(
            bootstrap_query
                .decisions
                .contains(&Decision::RequestCompleted {
                    request: RequestId::new(1),
                    from: provider.id.into(),
                    kind: RequestKind::FindNode {
                        target: Id::from(identity(0x01)),
                    },
                    contacts: 1,
                })
        );
    }

    #[test]
    fn mismatched_response_does_not_disturb_in_flight_request() {
        let mut core = Core::new(identity(0x01), ms(10));
        let provider = peer(0x02);
        let attacker = peer(0x03);

        for (at, peer) in [(ms(0), provider.clone()), (ms(1), attacker.clone())] {
            core.step(
                at,
                Input::Observation(Observation::InboundSessionConfirmed { peer }),
            );
        }
        let started = core.step(
            ms(2),
            Input::Command(Command::Bootstrap {
                seeds: vec![provider.clone()],
            }),
        );
        let started_query = started.effects.iter().find_map(|effect| match effect {
            Effect::SendRequest { request, .. } => Some(*request),
            _ => None,
        });
        assert_eq!(started_query, Some(RequestId::new(1)));

        let forged = core.step(
            ms(3),
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: attacker,
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        assert!(forged.decisions.contains(&Decision::RequestIgnored {
            request: RequestId::new(1),
            from: identity(0x03),
            reason: RequestIgnoreReason::PeerMismatch,
        }));
        assert_eq!(
            core.snapshot().queries[0].in_flight,
            vec![RequestId::new(1)]
        );

        let real = core.step(
            ms(4),
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: provider.clone(),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        assert!(real.decisions.contains(&Decision::RequestCompleted {
            request: RequestId::new(1),
            from: provider.id.into(),
            kind: RequestKind::FindNode {
                target: Id::from(identity(0x01)),
            },
            contacts: 0,
        }));
        assert!(core.snapshot().queries.is_empty());
    }

    #[test]
    fn alpha_limits_concurrent_queries_independently_of_k() {
        let mut core = params_core(identity(0x01), 10, 5, 2);
        let peers: Vec<_> = (0..4).map(|index| peer(0x10 + index)).collect();

        for peer in &peers {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
            );
        }
        let started = core.step(
            ms(1),
            Input::Command(Command::Bootstrap {
                seeds: peers.clone(),
            }),
        );
        let sent: Vec<(RequestId, Id)> = started
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } => Some((*request, Id::from(to.id))),
                _ => None,
            })
            .collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(core.snapshot().queries[0].in_flight.len(), 2);

        let (request, from) = sent[0];
        let responded = core.step(
            ms(2),
            Input::Observation(Observation::ResponseReceived {
                request,
                from: EndpointAddr::new(from.into()),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        let next: Vec<_> = responded
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } => Some((*request, Id::from(to.id))),
                _ => None,
            })
            .collect();
        assert_eq!(next.len(), 1);
        assert_ne!(next[0].0, request);
        assert_eq!(core.snapshot().queries[0].in_flight.len(), 2);
    }

    #[test]
    fn find_node_completes_with_closest_k_and_includes_unrequested_source() {
        let source = identity(0x01);
        let target_peer = identity(0x02);
        let mut core = params_core(source, 10, 3, 1);
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer(0x02) }),
        );

        let started = core.step(
            ms(1),
            Input::Command(Command::FindNode {
                target: Id::from(target_peer),
            }),
        );
        assert!(started.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryStarted { target, seeds: 1, .. }
                if *target == Id::from(target_peer)
        )));
        let request = started
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } if Id::from(to.id) == target_peer => Some(*request),
                _ => None,
            })
            .expect("target peer should be requested");

        let response = core.step(
            ms(2),
            Input::Observation(Observation::ResponseReceived {
                request,
                from: peer(0x02),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        let completed = response
            .decisions
            .iter()
            .find_map(|decision| match decision {
                Decision::QueryCompleted { query, closest, .. } if *query == QueryId::new(1) => {
                    Some(closest.clone())
                }
                _ => None,
            });
        let closest = completed.expect("query should complete");
        assert_eq!(closest[0].id, target_peer);
        assert!(closest.iter().any(|entry| entry.id == source));
        assert_eq!(closest.len(), 2);
    }

    #[test]
    fn concurrent_find_node_queries_do_not_replace_each_other() {
        let source = identity(0x01);
        let provider = peer(0x02);
        let mut core = params_core(source, 10, 3, 1);
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: provider.clone(),
            }),
        );

        let first = core.step(
            ms(1),
            Input::Command(Command::FindNode {
                target: Id::from(provider.id),
            }),
        );
        let second = core.step(
            ms(2),
            Input::Command(Command::FindNode {
                target: Id::from(provider.id),
            }),
        );
        let first_query = first
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, .. } => Some(*request),
                _ => None,
            })
            .unwrap();
        let second_query = second
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, .. } => Some(*request),
                _ => None,
            })
            .unwrap();
        assert_ne!(first_query, second_query);
        assert_eq!(core.snapshot().queries.len(), 2);
        assert!(
            core.snapshot()
                .queries
                .iter()
                .all(|query| query.in_flight.len() == 1)
        );

        let completed = core.step(
            ms(3),
            Input::Observation(Observation::ResponseReceived {
                request: first_query,
                from: provider.clone(),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        assert!(completed.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryCompleted { query, .. } if *query == QueryId::new(1)
        )));
        let snapshot = core.snapshot();
        assert_eq!(snapshot.queries.len(), 1);
        assert_eq!(snapshot.queries[0].query, QueryId::new(2));
        assert_eq!(snapshot.queries[0].in_flight, vec![second_query]);
    }

    #[test]
    fn timed_out_closest_candidate_is_replaced() {
        let source = identity(0x01);
        let near = peer(0x02);
        let next = peer(0x03);
        let mut core = config_core(source, 10, 5, 2, 1);
        for provider in [near.clone(), next.clone()] {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: provider }),
            );
        }

        let started = core.step(
            ms(1),
            Input::Command(Command::FindNode {
                target: Id::from(near.id),
            }),
        );
        let first_query = started
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } if to.id == near.id => Some(*request),
                _ => None,
            })
            .unwrap();

        let timed_out = core.step(
            ms(6),
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );
        assert!(timed_out.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestTimedOut { query, request, peer }
                if *query == Some(QueryId::new(1))
                    && *request == first_query
                    && *peer == Id::from(near.id)
        )));
        let second_query = timed_out
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } if to.id == next.id => Some(*request),
                _ => None,
            })
            .expect("query should try the next closest node after timeout");

        let completed = core.step(
            ms(7),
            Input::Observation(Observation::ResponseReceived {
                request: second_query,
                from: next.clone(),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        let closest = completed
            .decisions
            .iter()
            .find_map(|decision| match decision {
                Decision::QueryCompleted { closest, .. } => Some(closest.clone()),
                _ => None,
            })
            .unwrap();
        assert!(closest.iter().any(|entry| entry.id == Id::from(next.id)));
        assert!(closest.iter().all(|entry| entry.id != Id::from(near.id)));
        assert!(closest.iter().any(|entry| entry.id == source));
    }

    #[test]
    fn repeated_request_timeouts_evict_a_stale_route() {
        let source = identity(0x01);
        let peer = peer(0x02);
        let mut core = config_core(source, 10, 5, 3, 1);
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
        );
        assert!(core.routing().get(peer.id.into()).is_some());

        for (start, timer) in [(ms(1), TimerId(1)), (ms(7), TimerId(2))] {
            core.step(
                start,
                Input::Command(Command::FindNode {
                    target: Id::from(peer.id),
                }),
            );
            let outcome = core.step(
                start.saturating_add(ms(5)),
                Input::Observation(Observation::TimerFired { timer }),
            );
            assert!(
                outcome
                    .decisions
                    .iter()
                    .any(|decision| matches!(decision, Decision::RequestTimedOut { .. }))
            );
            if start == ms(1) {
                assert!(core.routing().get(peer.id.into()).is_some());
            } else {
                assert!(core.routing().get(peer.id.into()).is_none());
                assert!(outcome.decisions.iter().any(|decision| matches!(
                    decision,
                    Decision::Routing(RoutingChange::Removed { id, .. }) if *id == Id::from(peer.id)
                )));
            }
        }

        let outcome = core.step(
            ms(13),
            Input::Command(Command::FindNode {
                target: Id::from(peer.id),
            }),
        );
        assert!(outcome.effects.is_empty());
        assert!(outcome.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryCompleted { closest, .. } if closest.len() == 1
        )));
    }

    #[test]
    fn find_node_with_empty_routing_table_completes_with_source() {
        let source = identity(0x01);
        let mut core = Core::new(source, ms(10));
        let outcome = core.step(
            ms(0),
            Input::Command(Command::FindNode {
                target: Id::from(identity(0x02)),
            }),
        );
        assert!(outcome.effects.is_empty());
        let closest = outcome
            .decisions
            .iter()
            .find_map(|decision| match decision {
                Decision::QueryCompleted { closest, .. } => Some(closest.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(closest.len(), 1);
        assert_eq!(closest[0].id, source);
    }

    fn maintenance(
        refresh_interval: u64,
        ping_interval: u64,
        stale_timeout: u64,
        ping_backoff: u64,
    ) -> MaintenanceConfig {
        MaintenanceConfig {
            refresh_interval: ms(refresh_interval),
            ping_interval: ms(ping_interval),
            stale_timeout: ms(stale_timeout),
            ping_backoff: ms(ping_backoff),
        }
    }

    #[test]
    fn maintenance_pings_live_routes_and_answers_incoming_pings() {
        let source = identity(0x01);
        let remote = peer(0x02);
        let mut core = maintenance_core(source, 10, 50, 8, 3, maintenance(1000, 5, 100, 0));
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: remote.clone(),
            }),
        );

        let pinged = core.step(ms(5), Input::Command(Command::Maintain));
        let ping_request = pinged
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest {
                    request,
                    kind: RequestKind::Ping,
                    to,
                } if to.id == remote.id => Some(*request),
                _ => None,
            })
            .expect("maintenance should send a ping request");
        assert!(pinged.decisions.contains(&Decision::RequestStarted {
            request: ping_request,
            peer: remote.id.into(),
            kind: RequestKind::Ping,
        }));

        let answered = core.step(
            ms(6),
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: remote.clone(),
                kind: ResponseKind::Ping,
            }),
        );
        assert!(answered.decisions.contains(&Decision::RequestCompleted {
            request: RequestId::new(1),
            from: remote.id.into(),
            kind: RequestKind::Ping,
            contacts: 0,
        }));
        assert_eq!(core.routing().get(remote.id.into()).unwrap().last_seen(), ms(6));

        let inbound = core.step(
            ms(7),
            Input::Observation(Observation::RequestReceived {
                request: RequestId::new(9),
                from: remote.clone(),
                kind: RequestKind::Ping,
            }),
        );
        assert!(inbound.effects.contains(&Effect::SendResponse {
            request: RequestId::new(9),
            to: remote.clone(),
            kind: ResponseKind::Ping,
        }));
        assert!(inbound.decisions.contains(&Decision::RequestAnswered {
            request: RequestId::new(9),
            from: remote.id.into(),
            kind: RequestKind::Ping,
            contacts: 0,
        }));
        assert_eq!(core.routing().get(remote.id.into()).unwrap().last_seen(), ms(7));
    }

    #[test]
    fn maintenance_probes_stale_routes_before_eviction() {
        let source = identity(0x01);
        let stale = peer(0x02);
        let mut core = maintenance_core(source, 10, 50, 8, 3, maintenance(1000, 5, 10, 0));
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: stale.clone(),
            }),
        );
        // Age beyond stale_timeout must trigger a probe, not an immediate purge.
        let probed = core.step(ms(11), Input::Command(Command::Maintain));
        assert!(probed.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestStarted {
                peer,
                kind: RequestKind::Ping,
                ..
            } if *peer == Id::from(stale.id)
        )));
        assert!(!probed.routing_removed(stale.id.into()));
        assert!(core.routing().get(stale.id.into()).is_some());
        let ping_request = probed
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest {
                    request,
                    kind: RequestKind::Ping,
                    ..
                } => Some(*request),
                _ => None,
            })
            .expect("stale route should be probed");
        let answered = core.step(
            ms(12),
            Input::Observation(Observation::ResponseReceived {
                request: ping_request,
                from: stale.clone(),
                kind: ResponseKind::Ping,
            }),
        );
        assert!(core.routing().get(stale.id.into()).is_some());
        assert_eq!(core.routing().get(stale.id.into()).unwrap().last_seen(), ms(12));
        assert!(!answered.routing_removed(stale.id.into()));

        let remote = peer(0x03);
        let mut core = maintenance_core(source, 10, 10, 8, 3, maintenance(1000, 5, 1000, 0));
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: remote.clone(),
            }),
        );
        let pinged = core.step(ms(5), Input::Command(Command::Maintain));
        assert!(pinged.effects.iter().any(|effect| matches!(
            effect,
            Effect::SendRequest {
                kind: RequestKind::Ping,
                ..
            }
        )));
        let first_timeout = core.step(
            ms(15),
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );
        assert!(first_timeout.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestTimedOut {
                query: None,
                request,
                peer,
            } if *request == RequestId::new(1) && *peer == Id::from(remote.id)
        )));
        assert!(core.routing().get(remote.id.into()).is_some());

        let pinged_again = core.step(ms(16), Input::Command(Command::Maintain));
        let second_request = pinged_again
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest {
                    request,
                    kind: RequestKind::Ping,
                    ..
                } => Some(*request),
                _ => None,
            })
            .expect("second maintenance ping should be sent");
        assert_ne!(second_request, RequestId::new(1));
        let second_timeout = core.step(
            ms(26),
            Input::Observation(Observation::TimerFired { timer: TimerId(2) }),
        );
        assert!(second_timeout.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestTimedOut {
                query: None,
                request,
                peer,
            } if *request == second_request && *peer == Id::from(remote.id)
        )));
        assert!(core.routing().get(remote.id.into()).is_none());
        assert!(second_timeout.decisions.iter().any(|decision| matches!(
            decision,
            Decision::Routing(RoutingChange::Removed { id, .. }) if *id == Id::from(remote.id)
        )));
    }

    trait OutcomeExt {
        fn routing_removed(&self, id: Id) -> bool;
    }

    impl OutcomeExt for Outcome {
        fn routing_removed(&self, id: Id) -> bool {
            self.decisions.iter().any(|decision| {
                matches!(
                    decision,
                    Decision::Routing(
                        RoutingChange::Removed { id: removed, .. }
                            | RoutingChange::Replaced { evicted: removed, .. }
                    ) if *removed == id
                )
            })
        }
    }

    #[test]
    fn maintenance_refreshes_non_empty_buckets_with_deterministic_targets() {
        let source = identity(0x01);
        let remote = peer(0x02);
        let mut core = maintenance_core(source, 10, 50, 8, 3, maintenance(100, 1000, 1000, 0));
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: remote.clone(),
            }),
        );
        let bucket = core.routing().bucket_index(remote.id.into()).unwrap() as u8;

        let not_due = core.step(ms(99), Input::Command(Command::Maintain));
        assert!(
            !not_due
                .decisions
                .iter()
                .any(|decision| matches!(decision, Decision::BucketRefreshStarted { .. }))
        );

        let due = core.step(ms(100), Input::Command(Command::Maintain));
        let refresh = due
            .decisions
            .iter()
            .find_map(|decision| match decision {
                Decision::BucketRefreshStarted {
                    bucket: refreshed,
                    query,
                    target,
                } => Some((*refreshed, *query, *target)),
                _ => None,
            })
            .expect("stale bucket should schedule a refresh query");
        assert_eq!(refresh.0, bucket);
        assert_eq!(
            core.routing().bucket_index(refresh.2),
            Some(usize::from(bucket))
        );
        assert!(core.bucket_refresh_queries.contains_key(&refresh.1));
        assert!(due.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryStarted { target, .. } if *target == refresh.2
        )));
        assert!(due.effects.iter().any(|effect| matches!(
            effect,
            Effect::SendRequest {
                kind: RequestKind::FindNode { target },
                ..
            } if *target == refresh.2
        )));

        let again = core.step(ms(101), Input::Command(Command::Maintain));
        assert!(!again.decisions.iter().any(|decision| matches!(
            decision,
            Decision::BucketRefreshStarted { bucket: refreshed, .. } if *refreshed == bucket
        )));
    }

    #[test]
    fn maintenance_refreshes_on_interval_and_rebootstraps_an_empty_table() {
        let source = identity(0x01);
        let remote = peer(0x02);
        let mut core = maintenance_core(source, 10, 10, 8, 3, maintenance(20, 1000, 1000, 0));
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: remote.clone(),
            }),
        );

        let not_due = core.step(ms(19), Input::Command(Command::Maintain));
        assert!(not_due.effects.is_empty());
        let due = core.step(ms(20), Input::Command(Command::Maintain));
        assert!(due.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryStarted { target, seeds: 1, .. }
                if *target == Id::from(source)
        )));
        assert!(due.effects.iter().any(|effect| matches!(
            effect,
            Effect::SendRequest {
                kind: RequestKind::FindNode { target },
                ..
            } if *target == Id::from(source)
        )));

        let mut bootstrapping =
            maintenance_core(source, 10, 10, 8, 3, maintenance(1000, 1000, 1000, 0));
        bootstrapping.step(
            ms(0),
            Input::Command(Command::Bootstrap {
                seeds: vec![remote.clone()],
            }),
        );
        bootstrapping.step(
            ms(10),
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );
        assert!(bootstrapping.routing().is_empty());
        assert!(!bootstrapping.has_active_queries());

        let repopulated = bootstrapping.step(ms(11), Input::Command(Command::Maintain));
        assert!(repopulated.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryStarted { target, seeds: 1, .. }
                if *target == Id::from(source)
        )));
        assert!(repopulated.effects.iter().any(|effect| matches!(
            effect,
            Effect::Dial { peer, .. } if peer.id == remote.id
        )));
    }

    #[test]
    fn full_bucket_probes_oldest_and_replaces_only_after_probe_timeout() {
        let source = identity(0x01);
        let table = RoutingTable::with_k(source, 2);
        let bucket = table.bucket_index(identity(2)).unwrap();
        let candidates: Vec<EndpointAddr> = (2..=255)
            .map(peer)
            .filter(|candidate| table.bucket_index(candidate.id.into()) == Some(bucket))
            .take(3)
            .collect();
        assert_eq!(candidates.len(), 3);
        let mut core = maintenance_core(source, 10, 100, 2, 3, maintenance(1000, 1000, 10, 0));
        for peer in &candidates[..2] {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
            );
        }
        let offered = core.step(
            ms(11),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: candidates[2].clone(),
            }),
        );
        assert!(
            offered
                .decisions
                .contains(&Decision::Routing(RoutingChange::BucketFull {
                    id: candidates[2].id.into(),
                    bucket: bucket as u8,
                }))
        );
        assert!(
            !offered.decisions.iter().any(|decision| matches!(
                decision,
                Decision::Routing(RoutingChange::Replaced { .. })
            ))
        );
        assert!(core.routing().get(candidates[0].id.into()).is_some());
        assert!(core.routing().get(candidates[2].id.into()).is_none());
        let probe_request = offered
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest {
                    request,
                    to,
                    kind: RequestKind::Ping,
                } if to.id == candidates[0].id => Some(*request),
                _ => None,
            })
            .expect("full bucket should probe its least-recently-seen entry");
        let timeout_timer = offered
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::ScheduleTimer { timer, .. } => Some(*timer),
                _ => None,
            })
            .expect("probe schedules a timeout timer");

        let replaced = core.step(
            ms(111),
            Input::Observation(Observation::TimerFired {
                timer: timeout_timer,
            }),
        );
        assert!(replaced.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestTimedOut {
                query: None,
                request,
                peer,
            } if *request == probe_request && *peer == Id::from(candidates[0].id)
        )));
        assert!(
            replaced
                .decisions
                .contains(&Decision::Routing(RoutingChange::Replaced {
                    id: candidates[2].id.into(),
                    bucket: bucket as u8,
                    evicted: candidates[0].id.into(),
                }))
        );
        assert!(core.routing().get(candidates[0].id.into()).is_none());
        assert!(core.routing().get(candidates[1].id.into()).is_some());
        assert!(core.routing().get(candidates[2].id.into()).is_some());
    }

    #[test]
    fn responsive_oldest_entry_keeps_its_slot_when_a_probe_succeeds() {
        let source = identity(0x01);
        let table = RoutingTable::with_k(source, 2);
        let bucket = table.bucket_index(identity(2)).unwrap();
        let candidates: Vec<EndpointAddr> = (2..=255)
            .map(peer)
            .filter(|candidate| table.bucket_index(candidate.id.into()) == Some(bucket))
            .take(3)
            .collect();
        assert_eq!(candidates.len(), 3);
        let mut core = maintenance_core(source, 10, 100, 2, 3, maintenance(1000, 1000, 10, 0));
        for peer in &candidates[..2] {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
            );
        }
        let offered = core.step(
            ms(11),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: candidates[2].clone(),
            }),
        );
        let probe_request = offered
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest {
                    request,
                    kind: RequestKind::Ping,
                    ..
                } => Some(*request),
                _ => None,
            })
            .expect("probe started");
        let answered = core.step(
            ms(12),
            Input::Observation(Observation::ResponseReceived {
                request: probe_request,
                from: candidates[0].clone(),
                kind: ResponseKind::Ping,
            }),
        );
        assert!(
            !answered.decisions.iter().any(|decision| matches!(
                decision,
                Decision::Routing(RoutingChange::Replaced { .. })
            ))
        );
        assert!(core.routing().get(candidates[0].id.into()).is_some());
        assert!(core.routing().get(candidates[1].id.into()).is_some());
        assert!(core.routing().get(candidates[2].id.into()).is_none());
    }

    #[test]
    fn mismatched_response_kind_does_not_disturb_in_flight_request() {
        let source = identity(0x01);
        let remote = peer(0x02);
        let mut core = config_core(source, 10, 100, 8, 3);
        core.step(
            ms(0),
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: remote.clone(),
            }),
        );
        let started = core.step(
            ms(1),
            Input::Command(Command::FindNode {
                target: Id::from(remote.id),
            }),
        );
        let request = started
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, .. } => Some(*request),
                _ => None,
            })
            .unwrap();
        let ignored = core.step(
            ms(2),
            Input::Observation(Observation::ResponseReceived {
                request,
                from: remote.clone(),
                kind: ResponseKind::Ping,
            }),
        );
        assert!(ignored.decisions.contains(&Decision::RequestIgnored {
            request,
            from: remote.id.into(),
            reason: RequestIgnoreReason::KindMismatch,
        }));
        assert_eq!(core.snapshot().queries[0].in_flight, vec![request]);

        let completed = core.step(
            ms(3),
            Input::Observation(Observation::ResponseReceived {
                request,
                from: remote.clone(),
                kind: ResponseKind::FindNode { contacts: vec![] },
            }),
        );
        assert!(completed.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestCompleted {
                request: completed_request,
                kind: RequestKind::FindNode { .. },
                contacts: 0,
                ..
            } if *completed_request == request
        )));
        assert!(core.snapshot().queries.is_empty());
    }

    #[test]
    fn duplicate_dial_failure_after_connect_does_not_evict_peer() {
        let mut core = Core::new(identity(0x01), ms(10));
        let remote = peer(0x02);

        core.step(
            ms(0),
            Input::Command(Command::Connect {
                peer: remote.clone(),
            }),
        );
        core.step(
            ms(0),
            Input::Command(Command::Connect {
                peer: remote.clone(),
            }),
        );
        let connected = core.step(
            ms(4),
            Input::Observation(Observation::DialFinished {
                dial: DialId(1),
                result: DialResult::Connected,
            }),
        );
        assert!(connected.decisions.iter().any(|decision| matches!(
            decision,
            Decision::SessionEstablished { peer, .. } if peer.id == remote.id
        )));
        assert!(core.routing().get(remote.id.into()).is_some());

        let late_failure = core.step(
            ms(5),
            Input::Observation(Observation::DialFinished {
                dial: DialId(2),
                result: DialResult::Failed,
            }),
        );
        assert!(late_failure.decisions.iter().any(|decision| matches!(
            decision,
            Decision::DialFailed { dial, .. } if *dial == DialId(2)
        )));
        assert!(
            !late_failure.decisions.iter().any(|decision| matches!(
                decision,
                Decision::Routing(RoutingChange::Removed { .. })
            )),
            "a stale duplicate dial failure must not remove the live peer"
        );
        assert!(core.routing().get(remote.id.into()).is_some());
        assert_eq!(core.sessions().count(), 1);
    }

    #[test]
    fn cold_responder_expands_past_k_when_its_estimate_is_unknown() {
        let mut core = params_core(identity(0x01), 10, 2, 1);
        let requester = peer(0x02);
        let others = [peer(0x03), peer(0x04), peer(0x05)];
        for p in std::iter::once(&requester).chain(others.iter()) {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: p.clone() }),
            );
        }
        assert_eq!(core.routing().len(), 4);

        let outcome = core.step(
            ms(1),
            Input::Observation(Observation::RequestReceived {
                request: RequestId::new(1),
                from: requester.clone(),
                kind: RequestKind::FindNode {
                    target: Id::from(requester.id),
                },
            }),
        );
        let contacts = outcome
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendResponse {
                    kind: ResponseKind::FindNode { contacts },
                    ..
                } => Some(contacts),
                _ => None,
            })
            .expect("find_node is answered");
        assert_eq!(contacts.len(), 3);
        assert!(contacts.iter().all(|contact| contact.id != requester.id));
    }

    #[test]
    fn find_node_excludes_requester_before_applying_k() {
        let mut core = params_core(identity(0x01), 10, 2, 1);
        let requester = peer(0x02);
        let second = peer(0x03);
        let third = peer(0x04);
        for p in [&requester, &second, &third] {
            core.step(
                ms(0),
                Input::Observation(Observation::InboundSessionConfirmed { peer: p.clone() }),
            );
        }
        assert_eq!(core.routing().len(), 3);

        let outcome = core.step(
            ms(1),
            Input::Observation(Observation::RequestReceived {
                request: RequestId::new(1),
                from: requester.clone(),
                kind: RequestKind::FindNode {
                    target: Id::from(requester.id),
                },
            }),
        );
        let contacts = outcome
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendResponse {
                    kind: ResponseKind::FindNode { contacts },
                    ..
                } => Some(contacts),
                _ => None,
            })
            .expect("find_node is answered");
        assert_eq!(contacts.len(), 2);
        assert!(contacts.iter().all(|contact| contact.id != requester.id));
    }

    #[test]
    fn ids_are_deterministic_and_local_to_the_core() {
        let mut first = Core::new(identity(0x01), ms(10));
        let mut second = Core::new(identity(0x02), ms(10));

        let first_outcome =
            first.step(ms(0), Input::Command(Command::Connect { peer: peer(0x03) }));
        let second_outcome =
            second.step(ms(0), Input::Command(Command::Connect { peer: peer(0x04) }));

        for outcome in [first_outcome, second_outcome] {
            let dials: Vec<_> = outcome
                .effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Dial { dial, .. } | Effect::CancelDial { dial } => Some(*dial),
                    _ => None,
                })
                .collect();
            assert_eq!(dials, vec![DialId(1)]);
        }
    }
}
