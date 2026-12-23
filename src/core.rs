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

use std::collections::BTreeMap;

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use crate::Tick;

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

/// Opaque transport material used to reach a peer.
///
/// The core never inspects `ticket`. Its format belongs to the transport
/// adapter; the core only carries it back out in [`Effect::Dial`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    id: EndpointId,
    ticket: Vec<u8>,
}

impl Peer {
    pub fn new(id: EndpointId, ticket: impl Into<Vec<u8>>) -> Self {
        Self {
            id,
            ticket: ticket.into(),
        }
    }

    pub fn id(&self) -> EndpointId {
        self.id
    }

    pub fn ticket(&self) -> &[u8] {
        &self.ticket
    }
}

/// Local intent submitted to a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Ask the transport to establish a confirmed session with `peer`.
    Connect { peer: Peer },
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
    /// an RPC payload.
    InboundSessionConfirmed { peer: Peer },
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
    Dial { dial: DialId, peer: Peer },
    CancelDial { dial: DialId },
    ScheduleTimer { timer: TimerId, at: Tick },
    CancelTimer { timer: TimerId },
}

/// Semantic explanation of a transition.
///
/// Reasons use structured values rather than display strings so simulations
/// can filter, color, and aggregate them without parsing text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    DialStarted {
        dial: DialId,
        peer: Peer,
    },
    DialFailed {
        dial: DialId,
        peer: Peer,
    },
    DialTimedOut {
        dial: DialId,
        peer: Peer,
    },
    SessionEstablished {
        session: SessionId,
        peer: Peer,
        origin: SessionOrigin,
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
    peer: Peer,
    established_at: Tick,
    origin: SessionOrigin,
}

impl Session {
    pub fn peer(&self) -> &Peer {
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
    peer: Peer,
    timeout_timer: TimerId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimerPurpose {
    DialTimeout(DialId),
}

/// Serializable point-in-time view of a core for trace inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreSnapshot {
    pub identity: EndpointId,
    pub revision: u64,
    pub dials: Vec<DialSnapshot>,
    pub sessions: Vec<SessionSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialSnapshot {
    pub dial: DialId,
    pub peer: Peer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session: SessionId,
    pub peer: Peer,
    pub established_at: Tick,
    pub origin: SessionOrigin,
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
    dials: BTreeMap<DialId, PendingDial>,
    timers: BTreeMap<TimerId, TimerPurpose>,
    sessions: BTreeMap<SessionId, Session>,
}

impl Core {
    pub fn new(identity: EndpointId, connect_timeout: Tick) -> Self {
        Self {
            identity,
            connect_timeout,
            revision: 0,
            next_dial: 1,
            next_timer: 1,
            next_session: 1,
            dials: BTreeMap::new(),
            timers: BTreeMap::new(),
            sessions: BTreeMap::new(),
        }
    }

    pub fn identity(&self) -> EndpointId {
        self.identity
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn dial(&self, id: DialId) -> Option<&Peer> {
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

        outcome
    }

    fn handle_command(&mut self, at: Tick, command: Command, outcome: &mut Outcome) {
        match command {
            Command::Connect { peer } => {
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

                    let session = self.allocate_session();
                    self.sessions.insert(
                        session,
                        Session {
                            peer: pending.peer.clone(),
                            established_at: at,
                            origin: SessionOrigin::Outbound,
                        },
                    );
                    outcome.decisions.push(Decision::SessionEstablished {
                        session,
                        peer: pending.peer,
                        origin: SessionOrigin::Outbound,
                    });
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
                    outcome.decisions.push(Decision::DialFailed {
                        dial,
                        peer: pending.peer,
                    });
                }
            },
            Observation::InboundSessionConfirmed { peer } => {
                let session = self.allocate_session();
                self.sessions.insert(
                    session,
                    Session {
                        peer: peer.clone(),
                        established_at: at,
                        origin: SessionOrigin::Inbound,
                    },
                );
                outcome.decisions.push(Decision::SessionEstablished {
                    session,
                    peer,
                    origin: SessionOrigin::Inbound,
                });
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn identity(byte: u8) -> EndpointId {
        identity_from_seed([byte; 32])
    }

    fn identity_from_seed(seed: [u8; 32]) -> EndpointId {
        SecretKey::from_bytes(&seed).public()
    }

    fn peer(byte: u8) -> Peer {
        Peer::new(identity(byte), b"ticket".to_vec())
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

        let (session_id, session) = core.sessions().next().unwrap();
        assert_eq!(session_id, SessionId(1));
        assert_eq!(session.peer(), &peer);
        assert_eq!(session.established_at(), 120);
        assert_eq!(session.origin(), SessionOrigin::Outbound);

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
        assert!(core.dial(DialId(1)).is_none());
    }

    #[test]
    fn confirmed_inbound_session_is_recorded() {
        let mut core = Core::new(identity(0x01), 10);
        let peer = peer(0x03);

        let outcome = core.step(
            40,
            Input::Observation(Observation::InboundSessionConfirmed { peer: peer.clone() }),
        );
        assert!(outcome.effects.is_empty());
        assert_eq!(
            outcome.decisions,
            vec![Decision::SessionEstablished {
                session: SessionId(1),
                peer: peer.clone(),
                origin: SessionOrigin::Inbound,
            }]
        );

        let snapshot = core.snapshot();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.sessions[0].peer, peer);
        assert_eq!(snapshot.sessions[0].origin, SessionOrigin::Inbound);
    }

    #[test]
    fn ids_are_deterministic_and_local_to_the_core() {
        let mut first = Core::new(identity(0x01), 10);
        let mut second = Core::new(identity(0x02), 10);

        let first_outcome = first.step(0, Input::Command(Command::Connect { peer: peer(0x03) }));
        let second_outcome = second.step(0, Input::Command(Command::Connect { peer: peer(0x04) }));

        assert_eq!(
            first_outcome
                .effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Dial { dial, .. } | Effect::CancelDial { dial } => Some(*dial),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![DialId(1)]
        );
        assert_eq!(
            second_outcome
                .effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Dial { dial, .. } | Effect::CancelDial { dial } => Some(*dial),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![DialId(1)]
        );
    }
}
