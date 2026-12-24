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

pub mod id;
pub mod query;
pub mod routing;

use std::collections::BTreeMap;

use iroh_base::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

use self::id::Target;
use self::query::{ClosestNode, Query};
use self::routing::{BUCKET_SIZE, RoutingChange, RoutingSnapshot, RoutingTable};
use crate::Tick;

pub use self::query::{QueryId, RequestId};

/// Default number of requests a query may have in flight per node.
pub const DEFAULT_ALPHA: usize = 3;
/// Default deadline for an outbound request after it has been sent.
pub const DEFAULT_REQUEST_TIMEOUT: Tick = 100;
/// Confirmed failures before a routed peer is removed from the routing table.
pub const FAILURE_THRESHOLD: u32 = 2;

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
    FindNode { target: Target },
    /// Join the network through the supplied seed contacts.
    ///
    /// The node searches toward its own ID, confirming each returned contact
    /// through a real session before admitting it to routing.
    Bootstrap { seeds: Vec<EndpointAddr> },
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
        target: Target,
    },
    /// The answer to an earlier [`Effect::SendRequest`], received on a confirmed
    /// session with `from`.
    ResponseReceived {
        request: RequestId,
        from: EndpointAddr,
        contacts: Vec<EndpointAddr>,
    },
    /// A core-owned timer reached its scheduled tick.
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
        at: Tick,
    },
    CancelTimer {
        timer: TimerId,
    },
    /// Ask `to` for up to K nodes near `target`, where K is the
    /// simulation/protocol bucket width shared by all routing tables.
    SendRequest {
        request: RequestId,
        to: EndpointAddr,
        target: Target,
    },
    /// Answer an authenticated request. `contacts` are unverified hints.
    SendResponse {
        request: RequestId,
        to: EndpointAddr,
        contacts: Vec<EndpointAddr>,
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
        target: Target,
        seeds: usize,
    },
    RequestStarted {
        request: RequestId,
        peer: EndpointId,
        target: Target,
    },
    RequestAnswered {
        request: RequestId,
        from: EndpointId,
        target: Target,
        contacts: usize,
    },
    RequestCompleted {
        request: RequestId,
        from: EndpointId,
        contacts: usize,
    },
    RequestTimedOut {
        query: QueryId,
        request: RequestId,
        peer: EndpointId,
    },
    RequestIgnored {
        request: RequestId,
        from: EndpointId,
        reason: RequestIgnoreReason,
    },
    QueryCompleted {
        query: QueryId,
        target: Target,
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
    established_at: Tick,
    origin: SessionOrigin,
}

impl Session {
    pub fn peer(&self) -> &EndpointAddr {
        &self.peer
    }

    pub fn established_at(&self) -> Tick {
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
enum TimerPurpose {
    DialTimeout(DialId),
    RequestTimeout { query: QueryId, request: RequestId },
}

/// Serializable point-in-time view of a core for trace inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreSnapshot {
    pub identity: EndpointId,
    pub revision: u64,
    pub alpha: usize,
    pub dials: Vec<DialSnapshot>,
    pub sessions: Vec<SessionSnapshot>,
    pub routing: RoutingSnapshot,
    pub queries: Vec<QuerySnapshot>,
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
    pub established_at: Tick,
    pub origin: SessionOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuerySnapshot {
    pub query: QueryId,
    pub target: Target,
    pub candidates: Vec<EndpointId>,
    pub requested: Vec<EndpointId>,
    pub in_flight: Vec<RequestId>,
    pub in_flight_peers: Vec<EndpointId>,
    pub failed: Vec<EndpointId>,
    pub dialing: Vec<EndpointId>,
}

/// Per-node protocol state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Core {
    identity: EndpointId,
    connect_timeout: Tick,
    request_timeout: Tick,
    revision: u64,
    next_dial: u64,
    next_timer: u64,
    next_session: u64,
    next_request: u64,
    next_query: u64,
    dials: BTreeMap<DialId, PendingDial>,
    timers: BTreeMap<TimerId, TimerPurpose>,
    request_timers: BTreeMap<RequestId, TimerId>,
    requests: BTreeMap<RequestId, (QueryId, EndpointId)>,
    sessions: BTreeMap<SessionId, Session>,
    sessions_by_peer: BTreeMap<EndpointId, SessionId>,
    /// Transport hints keyed by node ID. Membership here is not routing or
    /// trust admission.
    contacts: BTreeMap<EndpointId, EndpointAddr>,
    routing: RoutingTable,
    failures: BTreeMap<EndpointId, u32>,
    alpha: usize,
    queries: BTreeMap<QueryId, Query>,
}

impl Core {
    pub fn new(identity: EndpointId, connect_timeout: Tick) -> Self {
        Self::with_config(
            identity,
            connect_timeout,
            DEFAULT_REQUEST_TIMEOUT,
            BUCKET_SIZE,
            DEFAULT_ALPHA,
        )
    }

    #[cfg(test)]
    pub(crate) fn with_params(
        identity: EndpointId,
        connect_timeout: Tick,
        k: usize,
        alpha: usize,
    ) -> Self {
        Self::with_config(identity, connect_timeout, DEFAULT_REQUEST_TIMEOUT, k, alpha)
    }

    pub(crate) fn with_config(
        identity: EndpointId,
        connect_timeout: Tick,
        request_timeout: Tick,
        k: usize,
        alpha: usize,
    ) -> Self {
        assert!(alpha > 0, "alpha must be positive");
        Self {
            identity,
            connect_timeout,
            request_timeout,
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
            routing: RoutingTable::with_k(identity, k),
            failures: BTreeMap::new(),
            alpha,
            queries: BTreeMap::new(),
        }
    }

    pub fn identity(&self) -> EndpointId {
        self.identity
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn has_active_queries(&self) -> bool {
        !self.queries.is_empty()
    }

    pub fn routing(&self) -> &RoutingTable {
        &self.routing
    }

    pub fn contact(&self, id: EndpointId) -> Option<&EndpointAddr> {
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
        CoreSnapshot {
            identity: self.identity,
            revision: self.revision,
            alpha: self.alpha,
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
    pub fn step(&mut self, at: Tick, input: Input) -> Outcome {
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

    fn handle_command(&mut self, at: Tick, command: Command, outcome: &mut Outcome) {
        match command {
            Command::Connect { peer } => self.begin_dial(peer, at, outcome),
            Command::FindNode { target } => {
                let initial = self.routing.ids().collect();
                self.start_query(target, initial, outcome);
            }
            Command::Bootstrap { seeds } => {
                let target = Target::from(self.identity);
                let mut initial = Vec::new();
                for seed in seeds {
                    if seed.id == self.identity {
                        continue;
                    }
                    self.contacts.entry(seed.id).or_insert_with(|| seed.clone());
                    initial.push(seed.id);
                }
                self.start_query(target, initial, outcome);
            }
        }
    }

    fn start_query(&mut self, target: Target, initial: Vec<EndpointId>, outcome: &mut Outcome) {
        let query_id = self.allocate_query();
        let mut query = Query::new(self.identity, target, self.routing.k(), self.alpha);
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
    }

    fn handle_observation(&mut self, at: Tick, observation: Observation, outcome: &mut Outcome) {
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
                    self.dial_succeeded_queries(pending.peer.id);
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
                    self.dial_failed_queries(pending.peer.id);
                    self.note_peer_failure(pending.peer.id, outcome);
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
                target,
            } => {
                if !self.has_session(from.id) {
                    outcome.decisions.push(Decision::RequestIgnored {
                        request,
                        from: from.id,
                        reason: RequestIgnoreReason::NoConfirmedSession,
                    });
                    return;
                }

                let contacts = self.answer_contacts(&target, from.id);
                let count = contacts.len();
                outcome.effects.push(Effect::SendResponse {
                    request,
                    to: from.clone(),
                    contacts,
                });
                outcome.decisions.push(Decision::RequestAnswered {
                    request,
                    from: from.id,
                    target,
                    contacts: count,
                });
                self.note_peer_success(from.id);
                let change = self.routing.insert(from.id, at);
                outcome.decisions.push(Decision::Routing(change));
            }
            Observation::ResponseReceived {
                request,
                from,
                contacts,
            } => {
                self.handle_response(at, request, from, contacts, outcome);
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
                        self.dial_failed_queries(pending.peer.id);
                        self.note_peer_failure(pending.peer.id, outcome);
                        outcome.effects.push(Effect::CancelDial { dial });
                        outcome.decisions.push(Decision::DialTimedOut {
                            dial,
                            peer: pending.peer,
                        });
                    }
                    TimerPurpose::RequestTimeout { query, request } => {
                        self.request_timers.remove(&request);
                        self.requests.remove(&request);
                        let peer = self
                            .queries
                            .get_mut(&query)
                            .and_then(|state| state.timeout_request(request));
                        if let Some(peer) = peer {
                            self.note_peer_failure(peer, outcome);
                            outcome.decisions.push(Decision::RequestTimedOut {
                                query,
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
        at: Tick,
        request: RequestId,
        from: EndpointAddr,
        contacts: Vec<EndpointAddr>,
        outcome: &mut Outcome,
    ) {
        if !self.has_session(from.id) {
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id,
                reason: RequestIgnoreReason::NoConfirmedSession,
            });
            return;
        }
        let Some((query_id, expected)) = self.requests.get(&request).copied() else {
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id,
                reason: RequestIgnoreReason::NotInFlight,
            });
            return;
        };
        if expected != from.id {
            // Do not remove the real in-flight request. Otherwise an unrelated
            // peer could guess a sequential ID and cancel a request to someone
            // else simply by sending a mismatched response.
            outcome.decisions.push(Decision::RequestIgnored {
                request,
                from: from.id,
                reason: RequestIgnoreReason::PeerMismatch,
            });
            return;
        }
        self.requests.remove(&request);

        self.cancel_request_timer(request, outcome);
        let count = contacts.len();
        let mut discovered = Vec::with_capacity(contacts.len());
        for peer in contacts {
            if peer.id == self.identity {
                continue;
            }
            self.contacts.entry(peer.id).or_insert_with(|| peer.clone());
            discovered.push(peer.id);
        }
        let completed = self
            .queries
            .get_mut(&query_id)
            .expect("query was found above")
            .complete_request(request, expected, &discovered);
        debug_assert_eq!(completed, Ok(expected));
        outcome.decisions.push(Decision::RequestCompleted {
            request,
            from: expected,
            contacts: count,
        });
        self.note_peer_success(expected);
        let change = self.routing.insert(expected, at);
        outcome.decisions.push(Decision::Routing(change));
    }

    fn establish_session(
        &mut self,
        at: Tick,
        peer: EndpointAddr,
        origin: SessionOrigin,
        outcome: &mut Outcome,
    ) {
        self.contacts.insert(peer.id, peer.clone());
        if let Some(&session) = self.sessions_by_peer.get(&peer.id) {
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
            self.note_peer_success(peer.id);
            let change = self.routing.insert(peer.id, at);
            outcome.decisions.push(Decision::Routing(change));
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
        self.sessions_by_peer.insert(peer.id, session);
        outcome.decisions.push(Decision::SessionEstablished {
            session,
            peer: peer.clone(),
            origin,
        });

        self.note_peer_success(peer.id);
        let change = self.routing.insert(peer.id, at);
        outcome.decisions.push(Decision::Routing(change));
    }

    fn begin_dial(&mut self, peer: EndpointAddr, at: Tick, outcome: &mut Outcome) {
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

    fn pump_queries(&mut self, at: Tick, outcome: &mut Outcome) {
        let ids: Vec<QueryId> = self.queries.keys().copied().collect();
        for query_id in ids {
            self.pump_query(query_id, at, outcome);
            let done = self.queries.get(&query_id).is_some_and(Query::is_done);
            if done {
                let query = self
                    .queries
                    .remove(&query_id)
                    .expect("query was observed just above");
                outcome.decisions.push(Decision::QueryCompleted {
                    query: query_id,
                    target: query.target(),
                    closest: query.closest(),
                });
            }
        }
    }

    fn pump_query(&mut self, query_id: QueryId, at: Tick, outcome: &mut Outcome) {
        loop {
            let Some(query) = self.queries.get(&query_id) else {
                return;
            };
            if query.available_slots() == 0 {
                return;
            }
            let Some(node) = query.next_candidate() else {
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
                self.queries
                    .get_mut(&query_id)
                    .expect("query exists")
                    .start_request(request, node);
                self.requests.insert(request, (query_id, node));
                outcome.effects.push(Effect::SendRequest {
                    request,
                    to: peer,
                    target,
                });
                self.schedule_request_timer(at, query_id, request, outcome);
                outcome.decisions.push(Decision::RequestStarted {
                    request,
                    peer: node,
                    target,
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

    fn schedule_request_timer(
        &mut self,
        at: Tick,
        query: QueryId,
        request: RequestId,
        outcome: &mut Outcome,
    ) {
        let timer = self.allocate_timer();
        self.timers
            .insert(timer, TimerPurpose::RequestTimeout { query, request });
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

    fn answer_contacts(&self, target: &Target, requester: EndpointId) -> Vec<EndpointAddr> {
        self.routing
            .closest(target, self.routing.k())
            .into_iter()
            .filter(|entry| entry.id() != requester)
            .filter_map(|entry| self.contacts.get(&entry.id()).cloned())
            .collect()
    }

    fn dial_succeeded_queries(&mut self, id: EndpointId) {
        for query in self.queries.values_mut() {
            query.dial_succeeded(id);
        }
    }

    fn dial_failed_queries(&mut self, id: EndpointId) {
        for query in self.queries.values_mut() {
            query.dial_failed(id);
        }
    }

    fn note_peer_success(&mut self, id: EndpointId) {
        self.failures.remove(&id);
    }

    fn note_peer_failure(&mut self, id: EndpointId, outcome: &mut Outcome) {
        if self.routing.get(id).is_none() {
            return;
        }
        let failures = self.failures.entry(id).or_insert(0);
        *failures += 1;
        if *failures < FAILURE_THRESHOLD {
            return;
        }
        self.failures.remove(&id);
        let Some(bucket) = self.routing.bucket_index(id) else {
            return;
        };
        if self.routing.remove(id).is_some() {
            outcome
                .decisions
                .push(Decision::Routing(RoutingChange::Removed {
                    id,
                    bucket: u8::try_from(bucket).expect("bucket index is below 256"),
                }));
        }
    }

    fn has_session(&self, id: EndpointId) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn identity(byte: u8) -> EndpointId {
        SecretKey::from_bytes(&[byte; 32]).public()
    }

    fn peer(byte: u8) -> EndpointAddr {
        identity(byte).into()
    }

    #[test]
    fn connect_schedules_dial_and_timeout_then_establishes_session() {
        let mut core = Core::new(identity(0x01), 30);
        let peer = peer(0x02);

        let outcome = core.step(100, Input::Command(Command::Connect { peer: peer.clone() }));
        assert_eq!(
            outcome.effects,
            vec![
                Effect::Dial {
                    dial: DialId(1),
                    peer: peer.clone()
                },
                Effect::ScheduleTimer {
                    timer: TimerId(1),
                    at: 130
                },
            ]
        );
        assert!(core.dial(DialId(1)).is_some());

        let outcome = core.step(
            120,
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
                id: peer.id,
                bucket: core.routing().bucket_index(peer.id).unwrap() as u8,
            })
        );

        let (session_id, session) = core.sessions().next().unwrap();
        assert_eq!(session_id, SessionId(1));
        assert_eq!(session.peer(), &peer);
        assert_eq!(session.established_at(), 120);
        assert_eq!(session.origin(), SessionOrigin::Outbound);
        assert!(core.routing().get(peer.id).is_some());

        let outcome = core.step(
            130,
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
        let mut core = Core::new(identity(0x01), 10);
        let peer = peer(0x02);

        core.step(5, Input::Command(Command::Connect { peer: peer.clone() }));
        let outcome = core.step(
            15,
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
            16,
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
        let mut core = Core::new(identity(0x01), 10);
        core.step(0, Input::Command(Command::Connect { peer: peer(0x02) }));
        let outcome = core.step(
            3,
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
        let mut core = Core::new(identity(0x01), 10);
        let peer = peer(0x03);

        let outcome = core.step(
            40,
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
            Decision::Routing(RoutingChange::Inserted { id, .. }) if id == peer.id
        ));

        let snapshot = core.snapshot();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.routing.node_count, 1);
        assert_eq!(core.contact(peer.id), Some(&peer));
    }

    #[test]
    fn returned_contacts_are_dialed_but_not_routed_until_confirmed() {
        let mut core = Core::new(identity(0x01), 10);
        let provider = peer(0x02);
        let candidate = peer(0x03);

        core.step(
            0,
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: provider.clone(),
            }),
        );
        let started = core.step(
            1,
            Input::Command(Command::Bootstrap {
                seeds: vec![provider.clone()],
            }),
        );
        let started_query = started.effects.iter().find_map(|effect| match effect {
            Effect::SendRequest { request, to, .. } => Some((*request, to.id)),
            _ => None,
        });
        assert_eq!(started_query, Some((RequestId::new(1), provider.id)));
        assert!(
            started
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::ScheduleTimer { .. }))
        );

        let bootstrap_query = core.step(
            2,
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: provider.clone(),
                contacts: vec![candidate.clone()],
            }),
        );

        assert_eq!(core.contact(candidate.id), Some(&candidate));
        assert!(core.routing().get(candidate.id).is_none());
        assert!(bootstrap_query.effects.iter().any(|effect| matches!(
            effect,
            Effect::Dial { peer, .. } if peer.id == candidate.id
        )));
        assert!(
            bootstrap_query
                .decisions
                .contains(&Decision::RequestCompleted {
                    request: RequestId::new(1),
                    from: provider.id,
                    contacts: 1,
                })
        );
    }

    #[test]
    fn mismatched_response_does_not_disturb_in_flight_request() {
        let mut core = Core::new(identity(0x01), 10);
        let provider = peer(0x02);
        let attacker = peer(0x03);

        for (at, peer) in [(0, provider.clone()), (1, attacker.clone())] {
            core.step(
                at,
                Input::Observation(Observation::InboundSessionConfirmed { peer }),
            );
        }
        let started = core.step(
            2,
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
            3,
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: attacker,
                contacts: vec![],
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
            4,
            Input::Observation(Observation::ResponseReceived {
                request: RequestId::new(1),
                from: provider.clone(),
                contacts: vec![],
            }),
        );
        assert!(real.decisions.contains(&Decision::RequestCompleted {
            request: RequestId::new(1),
            from: provider.id,
            contacts: 0,
        }));
        assert!(core.snapshot().queries.is_empty());
    }

    #[test]
    fn alpha_limits_concurrent_queries_independently_of_k() {
        let mut core = Core::with_params(identity(0x01), 10, 5, 2);
        let peers: Vec<_> = (0..4).map(|index| peer(0x10 + index)).collect();

        for peer in &peers {
            core.step(
                0,
                Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
            );
        }
        let started = core.step(
            1,
            Input::Command(Command::Bootstrap {
                seeds: peers.clone(),
            }),
        );
        let sent: Vec<(RequestId, EndpointId)> = started
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } => Some((*request, to.id)),
                _ => None,
            })
            .collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(core.snapshot().queries[0].in_flight.len(), 2);

        let (request, from) = sent[0];
        let responded = core.step(
            2,
            Input::Observation(Observation::ResponseReceived {
                request,
                from: EndpointAddr::new(from),
                contacts: vec![],
            }),
        );
        let next: Vec<_> = responded
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } => Some((*request, to.id)),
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
        let mut core = Core::with_params(source, 10, 3, 1);
        core.step(
            0,
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer(0x02) }),
        );

        let started = core.step(
            1,
            Input::Command(Command::FindNode {
                target: Target::from(target_peer),
            }),
        );
        assert!(started.decisions.iter().any(|decision| matches!(
            decision,
            Decision::QueryStarted { target, seeds: 1, .. }
                if *target == Target::from(target_peer)
        )));
        let request = started
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRequest { request, to, .. } if to.id == target_peer => Some(*request),
                _ => None,
            })
            .expect("target peer should be requested");

        let response = core.step(
            2,
            Input::Observation(Observation::ResponseReceived {
                request,
                from: peer(0x02),
                contacts: vec![],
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
        let mut core = Core::with_params(source, 10, 3, 1);
        core.step(
            0,
            Input::Observation(Observation::InboundSessionConfirmed {
                peer: provider.clone(),
            }),
        );

        let first = core.step(
            1,
            Input::Command(Command::FindNode {
                target: Target::from(provider.id),
            }),
        );
        let second = core.step(
            2,
            Input::Command(Command::FindNode {
                target: Target::from(provider.id),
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
            3,
            Input::Observation(Observation::ResponseReceived {
                request: first_query,
                from: provider.clone(),
                contacts: vec![],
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
        let mut core = Core::with_config(source, 10, 5, 2, 1);
        for provider in [near.clone(), next.clone()] {
            core.step(
                0,
                Input::Observation(Observation::InboundSessionConfirmed { peer: provider }),
            );
        }

        let started = core.step(
            1,
            Input::Command(Command::FindNode {
                target: Target::from(near.id),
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
            6,
            Input::Observation(Observation::TimerFired { timer: TimerId(1) }),
        );
        assert!(timed_out.decisions.iter().any(|decision| matches!(
            decision,
            Decision::RequestTimedOut { query, request, peer }
                if *query == QueryId::new(1)
                    && *request == first_query
                    && *peer == near.id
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
            7,
            Input::Observation(Observation::ResponseReceived {
                request: second_query,
                from: next.clone(),
                contacts: vec![],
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
        assert!(closest.iter().any(|entry| entry.id == next.id));
        assert!(closest.iter().all(|entry| entry.id != near.id));
        assert!(closest.iter().any(|entry| entry.id == source));
    }

    #[test]
    fn repeated_request_timeouts_evict_a_stale_route() {
        let source = identity(0x01);
        let peer = peer(0x02);
        let mut core = Core::with_config(source, 10, 5, 3, 1);
        core.step(
            0,
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
        );
        assert!(core.routing().get(peer.id).is_some());

        for (start, timer) in [(1, TimerId(1)), (7, TimerId(2))] {
            core.step(
                start,
                Input::Command(Command::FindNode {
                    target: Target::from(peer.id),
                }),
            );
            let outcome = core.step(
                start + 5,
                Input::Observation(Observation::TimerFired { timer }),
            );
            assert!(
                outcome
                    .decisions
                    .iter()
                    .any(|decision| matches!(decision, Decision::RequestTimedOut { .. }))
            );
            if start == 1 {
                assert!(core.routing().get(peer.id).is_some());
            } else {
                assert!(core.routing().get(peer.id).is_none());
                assert!(outcome.decisions.iter().any(|decision| matches!(
                    decision,
                    Decision::Routing(RoutingChange::Removed { id, .. }) if *id == peer.id
                )));
            }
        }

        let outcome = core.step(
            13,
            Input::Command(Command::FindNode {
                target: Target::from(peer.id),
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
        let mut core = Core::new(source, 10);
        let outcome = core.step(
            0,
            Input::Command(Command::FindNode {
                target: Target::from(identity(0x02)),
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

    #[test]
    fn ids_are_deterministic_and_local_to_the_core() {
        let mut first = Core::new(identity(0x01), 10);
        let mut second = Core::new(identity(0x02), 10);

        let first_outcome = first.step(0, Input::Command(Command::Connect { peer: peer(0x03) }));
        let second_outcome = second.step(0, Input::Command(Command::Connect { peer: peer(0x04) }));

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
