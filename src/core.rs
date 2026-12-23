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

use std::collections::{BTreeMap, BTreeSet};

use iroh_base::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

use crate::routing::{BUCKET_SIZE, RoutingChange, RoutingSnapshot, RoutingTable};
use crate::{Target, Tick};

/// Default number of lookup queries allowed in flight per node.
pub const DEFAULT_ALPHA: usize = 3;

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
}

/// Local intent submitted to a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Ask the transport to establish a confirmed session with `peer`.
    Connect { peer: EndpointAddr },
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
    /// A read-only query arrived on a confirmed session.
    QueryReceived {
        query: QueryId,
        from: EndpointAddr,
        target: Target,
    },
    /// The answer to an earlier [`Effect::SendQuery`], received on a confirmed
    /// session with `from`.
    QueryResponse {
        query: QueryId,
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

/// Requests emitted for the environment to execute.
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
    SendQuery {
        query: QueryId,
        to: EndpointAddr,
        target: Target,
    },
    /// Answer an authenticated query. `contacts` are unverified hints.
    SendQueryResponse {
        query: QueryId,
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
    Routing(RoutingChange),
    LookupStarted {
        target: Target,
        seeds: usize,
    },
    QueryStarted {
        query: QueryId,
        peer: EndpointId,
        target: Target,
    },
    QueryAnswered {
        query: QueryId,
        from: EndpointId,
        target: Target,
        contacts: usize,
    },
    QueryCompleted {
        query: QueryId,
        from: EndpointId,
        contacts: usize,
    },
    QueryIgnored {
        query: QueryId,
        from: EndpointId,
        reason: QueryIgnoreReason,
    },
    LookupCompleted {
        target: Target,
        discovered: usize,
        queried: usize,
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
pub enum QueryIgnoreReason {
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingDial {
    peer: EndpointAddr,
    timeout_timer: TimerId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimerPurpose {
    DialTimeout(DialId),
}

#[derive(Clone, Debug)]
struct Lookup {
    target: Target,
    candidates: BTreeSet<EndpointId>,
    queried: BTreeSet<EndpointId>,
    in_flight: BTreeMap<QueryId, EndpointId>,
    failed: BTreeSet<EndpointId>,
}

impl Lookup {
    fn new(target: Target) -> Self {
        Self {
            target,
            candidates: BTreeSet::new(),
            queried: BTreeSet::new(),
            in_flight: BTreeMap::new(),
            failed: BTreeSet::new(),
        }
    }
}

/// Serializable point-in-time view of a core for trace inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreSnapshot {
    pub identity: EndpointId,
    pub revision: u64,
    pub dials: Vec<DialSnapshot>,
    pub sessions: Vec<SessionSnapshot>,
    pub routing: RoutingSnapshot,
    pub lookup: Option<LookupSnapshot>,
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
pub struct LookupSnapshot {
    pub target: Target,
    pub candidates: Vec<EndpointId>,
    pub queried: Vec<EndpointId>,
    pub in_flight: Vec<QueryId>,
    pub failed: Vec<EndpointId>,
}

/// Per-node protocol state.
#[derive(Clone, Debug)]
pub struct Core {
    identity: EndpointId,
    connect_timeout: Tick,
    revision: u64,
    next_dial: u64,
    next_timer: u64,
    next_session: u64,
    next_query: u64,
    dials: BTreeMap<DialId, PendingDial>,
    timers: BTreeMap<TimerId, TimerPurpose>,
    sessions: BTreeMap<SessionId, Session>,
    /// Transport hints keyed by node ID. Membership here is not routing or
    /// trust admission.
    contacts: BTreeMap<EndpointId, EndpointAddr>,
    routing: RoutingTable,
    alpha: usize,
    lookup: Option<Lookup>,
}

impl Core {
    pub fn new(identity: EndpointId, connect_timeout: Tick) -> Self {
        Self::with_params(identity, connect_timeout, BUCKET_SIZE, DEFAULT_ALPHA)
    }

    pub(crate) fn with_params(
        identity: EndpointId,
        connect_timeout: Tick,
        k: usize,
        alpha: usize,
    ) -> Self {
        assert!(alpha > 0, "alpha must be positive");
        Self {
            identity,
            connect_timeout,
            revision: 0,
            next_dial: 1,
            next_timer: 1,
            next_session: 1,
            next_query: 1,
            dials: BTreeMap::new(),
            timers: BTreeMap::new(),
            sessions: BTreeMap::new(),
            contacts: BTreeMap::new(),
            routing: RoutingTable::with_k(identity, k),
            alpha,
            lookup: None,
        }
    }

    pub fn identity(&self) -> EndpointId {
        self.identity
    }

    pub fn revision(&self) -> u64 {
        self.revision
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
            lookup: self.lookup.as_ref().map(|lookup| LookupSnapshot {
                target: lookup.target,
                candidates: lookup.candidates.iter().copied().collect(),
                queried: lookup.queried.iter().copied().collect(),
                in_flight: lookup.in_flight.keys().copied().collect(),
                failed: lookup.failed.iter().copied().collect(),
            }),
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
        self.pump_lookup(at, &mut outcome);

        outcome
    }

    fn handle_command(&mut self, at: Tick, command: Command, outcome: &mut Outcome) {
        match command {
            Command::Connect { peer } => self.begin_dial(peer, at, outcome),
            Command::Bootstrap { seeds } => {
                let target = Target::from(self.identity);
                let mut lookup = Lookup::new(target);
                for seed in seeds {
                    if seed.id == self.identity {
                        continue;
                    }
                    self.contacts.entry(seed.id).or_insert_with(|| seed.clone());
                    lookup.candidates.insert(seed.id);
                }
                let seed_count = lookup.candidates.len();
                lookup.candidates.insert(self.identity);
                self.lookup = Some(lookup);
                outcome.decisions.push(Decision::LookupStarted {
                    target,
                    seeds: seed_count,
                });
            }
        }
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
                    self.mark_lookup_failed(pending.peer.id);
                    outcome.decisions.push(Decision::DialFailed {
                        dial,
                        peer: pending.peer,
                    });
                }
            },
            Observation::InboundSessionConfirmed { peer } => {
                self.establish_session(at, peer, SessionOrigin::Inbound, outcome);
            }
            Observation::QueryReceived {
                query,
                from,
                target,
            } => {
                if !self.has_session(from.id) {
                    outcome.decisions.push(Decision::QueryIgnored {
                        query,
                        from: from.id,
                        reason: QueryIgnoreReason::NoConfirmedSession,
                    });
                    return;
                }

                let contacts = self.answer_contacts(&target, from.id);
                let count = contacts.len();
                outcome.effects.push(Effect::SendQueryResponse {
                    query,
                    to: from.clone(),
                    contacts,
                });
                outcome.decisions.push(Decision::QueryAnswered {
                    query,
                    from: from.id,
                    target,
                    contacts: count,
                });
                let change = self.routing.insert(from.id, at);
                outcome.decisions.push(Decision::Routing(change));
            }
            Observation::QueryResponse {
                query,
                from,
                contacts,
            } => {
                self.handle_query_response(at, query, from, contacts, outcome);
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
                        self.mark_lookup_failed(pending.peer.id);
                        outcome.effects.push(Effect::CancelDial { dial });
                        outcome.decisions.push(Decision::DialTimedOut {
                            dial,
                            peer: pending.peer,
                        });
                    }
                }
            }
        }
    }

    fn handle_query_response(
        &mut self,
        at: Tick,
        query: QueryId,
        from: EndpointAddr,
        contacts: Vec<EndpointAddr>,
        outcome: &mut Outcome,
    ) {
        if !self.has_session(from.id) {
            outcome.decisions.push(Decision::QueryIgnored {
                query,
                from: from.id,
                reason: QueryIgnoreReason::NoConfirmedSession,
            });
            return;
        }
        let Some(lookup) = self.lookup.as_mut() else {
            outcome.decisions.push(Decision::QueryIgnored {
                query,
                from: from.id,
                reason: QueryIgnoreReason::NotInFlight,
            });
            return;
        };
        let Some(expected) = lookup.in_flight.get(&query).copied() else {
            outcome.decisions.push(Decision::QueryIgnored {
                query,
                from: from.id,
                reason: QueryIgnoreReason::NotInFlight,
            });
            return;
        };
        if expected != from.id {
            // Do not remove the real in-flight query. Otherwise an unrelated
            // peer could guess a sequential ID and cancel a query to someone
            // else simply by sending a mismatched response.
            outcome.decisions.push(Decision::QueryIgnored {
                query,
                from: from.id,
                reason: QueryIgnoreReason::PeerMismatch,
            });
            return;
        }

        lookup.in_flight.remove(&query);
        lookup.queried.insert(expected);
        let count = contacts.len();
        for peer in contacts {
            if peer.id == self.identity {
                continue;
            }
            self.contacts.entry(peer.id).or_insert_with(|| peer.clone());
            lookup.candidates.insert(peer.id);
        }
        outcome.decisions.push(Decision::QueryCompleted {
            query,
            from: expected,
            contacts: count,
        });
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
        let session = self.allocate_session();
        self.sessions.insert(
            session,
            Session {
                peer: peer.clone(),
                established_at: at,
                origin,
            },
        );
        self.contacts.insert(peer.id, peer.clone());
        outcome.decisions.push(Decision::SessionEstablished {
            session,
            peer: peer.clone(),
            origin,
        });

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

    fn pump_lookup(&mut self, at: Tick, outcome: &mut Outcome) {
        let Some(lookup) = self.lookup.as_ref() else {
            return;
        };
        let target = lookup.target;
        let mut ranked: Vec<(Target, EndpointId)> = lookup
            .candidates
            .iter()
            .copied()
            .map(|id| (Target::from(id), id))
            .collect();
        ranked.sort_unstable_by_key(|(id_target, _)| id_target.distance_to(&target));
        let top: Vec<EndpointId> = ranked
            .into_iter()
            .take(self.routing.k())
            .map(|(_, id)| id)
            .collect();

        let active_dials = lookup
            .candidates
            .iter()
            .filter(|id| {
                !lookup.queried.contains(*id)
                    && !lookup.failed.contains(*id)
                    && self.is_dialing(**id)
            })
            .count();
        let slots = self
            .alpha
            .saturating_sub(lookup.in_flight.len() + active_dials);

        let mut eligible = Vec::new();
        let mut missing = Vec::new();
        for id in &top {
            if *id == self.identity {
                continue;
            }
            if lookup.queried.contains(id) || lookup.failed.contains(id) {
                continue;
            }
            if lookup.in_flight.values().any(|peer| peer == id) {
                continue;
            }
            if self.is_dialing(*id) {
                continue;
            }
            if self.contacts.contains_key(id) {
                eligible.push(*id);
            } else {
                missing.push(*id);
            }
        }
        if let Some(lookup) = self.lookup.as_mut() {
            lookup.failed.extend(missing);
        }

        for id in eligible.into_iter().take(slots) {
            let peer = self.contacts[&id].clone();
            if self.has_session(id) {
                let query = self.allocate_query();
                if let Some(lookup) = self.lookup.as_mut() {
                    lookup.in_flight.insert(query, id);
                }
                outcome.effects.push(Effect::SendQuery {
                    query,
                    to: peer,
                    target,
                });
                outcome.decisions.push(Decision::QueryStarted {
                    query,
                    peer: id,
                    target,
                });
            } else {
                self.begin_dial(peer, at, outcome);
            }
        }

        let Some(lookup) = self.lookup.as_ref() else {
            return;
        };
        let all_terminal = top.iter().all(|id| {
            *id == self.identity
                || lookup.queried.contains(id)
                || lookup.failed.contains(id)
                || !self.contacts.contains_key(id)
        });
        let dialing = top.iter().any(|id| {
            *id != self.identity
                && !lookup.queried.contains(id)
                && !lookup.failed.contains(id)
                && self.contacts.contains_key(id)
                && self.is_dialing(*id)
        });
        if lookup.in_flight.is_empty() && all_terminal && !dialing {
            let lookup = self.lookup.take().expect("lookup was just observed");
            outcome.decisions.push(Decision::LookupCompleted {
                target: lookup.target,
                discovered: lookup.candidates.len(),
                queried: lookup.queried.len(),
            });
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

    fn mark_lookup_failed(&mut self, id: EndpointId) {
        if let Some(lookup) = self.lookup.as_mut()
            && lookup.candidates.contains(&id)
        {
            lookup.failed.insert(id);
        }
    }

    fn has_session(&self, id: EndpointId) -> bool {
        self.sessions.values().any(|session| session.peer.id == id)
    }

    fn is_dialing(&self, id: EndpointId) -> bool {
        self.dials.values().any(|dial| dial.peer.id == id)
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

    fn allocate_query(&mut self) -> QueryId {
        let id = QueryId(self.next_query);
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
        assert!(matches!(
            started.effects.as_slice(),
            [Effect::SendQuery { query, to, .. }]
                if query.get() == 1 && to.id == provider.id
        ));

        let bootstrap_query = core.step(
            2,
            Input::Observation(Observation::QueryResponse {
                query: QueryId(1),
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
                .contains(&Decision::QueryCompleted {
                    query: QueryId(1),
                    from: provider.id,
                    contacts: 1,
                })
        );
    }

    #[test]
    fn mismatched_response_does_not_disturb_in_flight_query() {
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
        assert!(matches!(
            started.effects.as_slice(),
            [Effect::SendQuery { query, .. }] if query.get() == 1
        ));

        let forged = core.step(
            3,
            Input::Observation(Observation::QueryResponse {
                query: QueryId(1),
                from: attacker,
                contacts: vec![],
            }),
        );
        assert!(forged.decisions.contains(&Decision::QueryIgnored {
            query: QueryId(1),
            from: identity(0x03),
            reason: QueryIgnoreReason::PeerMismatch,
        }));
        assert_eq!(core.snapshot().lookup.unwrap().in_flight, vec![QueryId(1)]);

        let real = core.step(
            4,
            Input::Observation(Observation::QueryResponse {
                query: QueryId(1),
                from: provider.clone(),
                contacts: vec![],
            }),
        );
        assert!(real.decisions.contains(&Decision::QueryCompleted {
            query: QueryId(1),
            from: provider.id,
            contacts: 0,
        }));
        assert!(core.snapshot().lookup.is_none());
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
        let sent: Vec<(QueryId, EndpointId)> = started
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendQuery { query, to, .. } => Some((*query, to.id)),
                _ => None,
            })
            .collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(core.snapshot().lookup.unwrap().in_flight.len(), 2);

        let (query, from) = sent[0];
        let responded = core.step(
            2,
            Input::Observation(Observation::QueryResponse {
                query,
                from: EndpointAddr::new(from),
                contacts: vec![],
            }),
        );
        let next: Vec<_> = responded
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SendQuery { query, to, .. } => Some((*query, to.id)),
                _ => None,
            })
            .collect();
        assert_eq!(next.len(), 1);
        assert_ne!(next[0].0, query);
        assert_eq!(core.snapshot().lookup.unwrap().in_flight.len(), 2);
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
