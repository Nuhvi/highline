//! Declarative scenarios and convergence measurements for the DHT harness.
//!
//! A scenario schedules actor state changes and commands on the world's
//! discrete-event queue. It never drains the world between joins, so
//! independent joins, queries, and deliveries can interleave naturally.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use super::attack::{self, AttackPlan};
use super::sim::{ActorId, World, WorldConfig, WorldError, identity_from_seed};
use crate::core::{Command, Decision};
use std::time::Duration;

use crate::{Distance, Target};

const fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn scale(interval: Duration, count: usize) -> Duration {
    interval.saturating_mul(u32::try_from(count).unwrap_or(u32::MAX))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScenarioKind {
    Bootstrap,
    WarmJoin,
    ChurnRejoin,
    QuerySweep,
    VerticalTargetEclipse,
    VerticalTargetEclipseNaive,
    VerticalBucketSaturation,
}

impl ScenarioKind {
    pub const ALL: [Self; 7] = [
        Self::Bootstrap,
        Self::WarmJoin,
        Self::ChurnRejoin,
        Self::QuerySweep,
        Self::VerticalTargetEclipse,
        Self::VerticalTargetEclipseNaive,
        Self::VerticalBucketSaturation,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::WarmJoin => "warm-join",
            Self::ChurnRejoin => "churn-rejoin",
            Self::QuerySweep => "query-sweep",
            Self::VerticalTargetEclipse => "vertical-target-eclipse",
            Self::VerticalTargetEclipseNaive => "vertical-target-eclipse-naive",
            Self::VerticalBucketSaturation => "vertical-bucket-saturation",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "bootstrap" => Some(Self::Bootstrap),
            "warm-join" => Some(Self::WarmJoin),
            "churn-rejoin" => Some(Self::ChurnRejoin),
            "query-sweep" => Some(Self::QuerySweep),
            "vertical-target-eclipse" | "sybil-target-eclipse" => Some(Self::VerticalTargetEclipse),
            "vertical-target-eclipse-naive" | "naive-sybil-target-eclipse" => {
                Some(Self::VerticalTargetEclipseNaive)
            }
            "vertical-bucket-saturation" | "sybil-bucket-saturation" => {
                Some(Self::VerticalBucketSaturation)
            }
            _ => None,
        }
    }

    pub fn is_attack(self) -> bool {
        matches!(
            self,
            Self::VerticalTargetEclipse
                | Self::VerticalTargetEclipseNaive
                | Self::VerticalBucketSaturation
        )
    }
}

/// When Sybils join relative to the honest network's first lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SybilJoinTiming {
    /// Sybils join before honest nodes connect to each other or run lookups.
    Early,
    /// Sybils join after honest nodes have connected and run baseline lookups.
    Late,
}

/// How tightly a vertical target-eclipse cluster is packed around the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SybilSpread {
    /// Uniformly anywhere inside the ball containing the `K` closest honest nodes.
    Spread,
    /// Packed an additional four bits closer to the target than the closest honest node.
    Tight,
}

/// Attack-specific parameters layered on top of [`ScenarioConfig`].
///
/// For `TargetEclipse`, `nodes` is the number of honest nodes. For
/// `BucketSaturation`, `nodes` is the number of honest newcomers; the victim is
/// additional. `seeds`, jitter, loss, and the other generic scenario knobs do
/// not apply to the attack scenarios.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackParams {
    TargetEclipse { sybils: usize },
    BucketSaturation { bucket_count: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScenarioRole {
    Member,
    Sybil,
    Victim,
    Newcomer,
}

impl ScenarioRole {
    pub fn name(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Sybil => "sybil",
            Self::Victim => "victim",
            Self::Newcomer => "newcomer",
        }
    }
}

/// Actor-side maintenance polling schedule.
///
/// Every actor is asked to run [`Command::Maintain`] at `interval` until
/// `until`. The core still decides whether pings, stale purges, self-refresh,
/// or bucket refresh are actually due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaintenancePoll {
    pub interval: Duration,
    pub until: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioConfig {
    pub kind: ScenarioKind,
    pub nodes: usize,
    pub seeds: usize,
    pub latency: Duration,
    pub reply_delay: Duration,
    pub jitter: Duration,
    pub schedule_seed: u64,
    pub request_timeout: Duration,
    pub loss_per_mille: u16,
    pub duplicate_per_mille: u16,
    /// Number of schedule seeds evaluated by the web convergence report.
    pub sweep_runs: usize,
    pub k: usize,
    pub alpha: usize,
    /// Spacing between scheduled join/rejoin events.
    pub join_interval: Duration,
    /// Set for Sybil attack scenarios; ignored by ordinary scenarios.
    pub attack: Option<AttackParams>,
    /// When vertical target-eclipse Sybils join relative to honest activity.
    pub sybil_join_timing: SybilJoinTiming,
    /// Spatial concentration of vertical target-eclipse Sybils.
    pub sybil_spread: SybilSpread,
    /// Optional actor-side periodic `Maintain` polling schedule.
    pub maintenance_poll: Option<MaintenancePoll>,
}

impl ScenarioConfig {
    pub fn new(kind: ScenarioKind, nodes: usize, seeds: usize) -> Self {
        let mut config = Self {
            kind,
            nodes,
            seeds,
            latency: ms(5),
            reply_delay: Duration::ZERO,
            jitter: Duration::ZERO,
            schedule_seed: 0,
            request_timeout: ms(100),
            loss_per_mille: 0,
            duplicate_per_mille: 0,
            sweep_runs: 1,
            k: 8,
            alpha: 3,
            join_interval: ms(4),
            attack: None,
            sybil_join_timing: SybilJoinTiming::Late,
            sybil_spread: SybilSpread::Spread,
            maintenance_poll: None,
        };
        config.normalize();
        config
    }

    fn normalize(&mut self) {
        self.seeds = self.seeds.clamp(1, self.nodes.saturating_sub(1).max(1));
    }

    pub fn world_config(&self) -> WorldConfig {
        WorldConfig {
            latency: self.latency,
            reply_delay: self.reply_delay,
            jitter: self.jitter,
            seed: self.schedule_seed,
            k: self.k,
            alpha: self.alpha,
            request_timeout: self.request_timeout,
            maintenance: crate::core::MaintenanceConfig::default(),
            order: if self.jitter.is_zero()
                && self.schedule_seed == 0
                && self.reply_delay.is_zero()
                && self.loss_per_mille == 0
                && self.duplicate_per_mille == 0
            {
                super::sim::EventOrder::Fifo
            } else {
                super::sim::EventOrder::Seeded
            },
            loss_per_mille: self.loss_per_mille,
            duplicate_per_mille: self.duplicate_per_mille,
        }
    }

    pub(crate) fn settle_pad(&self) -> Duration {
        self.request_timeout
            .saturating_add(
                self.latency
                    .saturating_add(self.reply_delay)
                    .saturating_mul(8),
            )
            .saturating_add(self.jitter)
            .saturating_add(ms(20))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioActor {
    pub index: usize,
    pub label: String,
    pub identity: EndpointId,
    pub address: IpAddr,
    pub seed: bool,
    pub initial_online: bool,
    pub role: ScenarioRole,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionKind {
    SetOnline(bool),
    Command(Command),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledAction {
    pub at: Duration,
    pub actor: usize,
    pub action: ActionKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scenario {
    pub kind: ScenarioKind,
    pub config: ScenarioConfig,
    pub actors: Vec<ScenarioActor>,
    pub actions: Vec<ScheduledAction>,
    /// Attack metadata used to measure an attack scenario after it runs.
    pub attack_plan: Option<AttackPlan>,
}

impl Scenario {
    pub fn build(kind: ScenarioKind, config: ScenarioConfig) -> Self {
        let mut config = config;
        config.kind = kind;
        config.normalize();
        let mut scenario = Self {
            kind,
            config,
            actors: Vec::new(),
            actions: Vec::new(),
            attack_plan: None,
        };
        match kind {
            ScenarioKind::VerticalTargetEclipse => scenario.build_sybil_eclipse(),
            ScenarioKind::VerticalTargetEclipseNaive => {
                scenario.config.sybil_spread = SybilSpread::Tight;
                scenario.build_sybil_eclipse()
            }
            ScenarioKind::VerticalBucketSaturation => scenario.build_sybil_bucket_saturation(),
            _ => {
                let mut actors: Vec<ScenarioActor> =
                    (0..scenario.config.nodes).map(actor_spec).collect();
                for actor in &mut actors {
                    actor.seed = actor.index < scenario.config.seeds;
                    actor.initial_online = actor.seed;
                }
                scenario.actors = actors;
                match kind {
                    ScenarioKind::Bootstrap => scenario.build_bootstrap(),
                    ScenarioKind::WarmJoin => scenario.build_warm_join(),
                    ScenarioKind::ChurnRejoin => scenario.build_churn_rejoin(),
                    ScenarioKind::QuerySweep => scenario.build_query_sweep(),
                    ScenarioKind::VerticalTargetEclipse
                    | ScenarioKind::VerticalTargetEclipseNaive
                    | ScenarioKind::VerticalBucketSaturation => unreachable!(),
                }
            }
        }
        scenario.add_maintenance_poll();
        scenario.actions.sort_by_key(|action| action.at);
        scenario
    }

    fn add_maintenance_poll(&mut self) {
        let Some(poll) = self.config.maintenance_poll else {
            return;
        };
        assert!(
            !poll.interval.is_zero(),
            "maintenance poll interval must be positive"
        );
        // Sybils use attacker-controlled routing tables, so honest
        // maintenance polling would only add simulation noise.
        let polled: Vec<usize> = self
            .actors
            .iter()
            .enumerate()
            .filter_map(|(index, actor)| (actor.role != ScenarioRole::Sybil).then_some(index))
            .collect();
        let mut at = poll.interval;
        while at <= poll.until {
            for index in &polled {
                self.schedule_command(at, *index, Command::Maintain);
            }
            at = at.saturating_add(poll.interval);
        }
    }

    fn build_sybil_eclipse(&mut self) {
        let sybils = match self.config.attack {
            Some(AttackParams::TargetEclipse { sybils }) => sybils,
            None => attack::minimum_target_eclipse_sybils(self.config.k),
            Some(AttackParams::BucketSaturation { .. }) => {
                panic!("vertical target-eclipse scenario requires TargetEclipse attack params")
            }
        };
        assert!(
            sybils >= attack::minimum_target_eclipse_sybils(self.config.k),
            "target-eclipse Sybil count must exceed 4 * K"
        );
        let setup = attack::prepare_target_eclipse(
            self.config.nodes,
            sybils,
            self.config.k,
            self.config.sybil_spread,
        );
        let honest_count = setup.honest.len();
        let mut actors: Vec<ScenarioActor> = setup
            .honest
            .iter()
            .enumerate()
            .map(|(index, (identity, address))| ScenarioActor {
                index,
                label: format!("N{}", index + 1),
                identity: *identity,
                address: *address,
                seed: index == 0,
                initial_online: true,
                role: ScenarioRole::Member,
            })
            .collect();
        let sybil_start = actors.len();
        actors.extend(
            setup
                .placements
                .iter()
                .enumerate()
                .map(|(offset, placement)| ScenarioActor {
                    index: sybil_start + offset,
                    label: format!("S{}", offset + 1),
                    identity: placement.identity,
                    address: placement.address,
                    seed: false,
                    initial_online: false,
                    role: ScenarioRole::Sybil,
                }),
        );
        self.actors = actors;

        let target = setup.target;
        let settle = self.config.settle_pad();
        let (baseline_query_at, join_at, attack_query_at) = match self.config.sybil_join_timing {
            SybilJoinTiming::Late => {
                let baseline_query_at = ms(2).saturating_add(settle);
                let join_at = baseline_query_at
                    .saturating_add(settle)
                    .saturating_add(ms(2));
                let attack_query_at = join_at
                    .saturating_add(ms(2 + sybils as u64))
                    .saturating_add(settle);
                for left in 0..honest_count {
                    for (identity, _) in setup.honest.iter().skip(left + 1) {
                        self.schedule_command(
                            ms(1),
                            left,
                            Command::Connect {
                                peer: (*identity).into(),
                            },
                        );
                    }
                }
                for actor in 0..honest_count {
                    self.schedule_command(baseline_query_at, actor, Command::FindNode { target });
                }
                for offset in 0..sybils {
                    let actor = sybil_start + offset;
                    self.schedule_online(join_at, actor, true);
                    self.schedule_command(
                        join_at.saturating_add(ms(1 + offset as u64)),
                        actor,
                        Command::Bootstrap {
                            seeds: vec![setup.honest[0].0.into()],
                        },
                    );
                }
                (baseline_query_at, join_at, attack_query_at)
            }
            SybilJoinTiming::Early => {
                let join_at = ms(1);
                for offset in 0..sybils {
                    let actor = sybil_start + offset;
                    self.schedule_online(join_at, actor, true);
                    self.schedule_command(
                        join_at.saturating_add(ms(1 + offset as u64)),
                        actor,
                        Command::Bootstrap {
                            seeds: vec![setup.honest[0].0.into()],
                        },
                    );
                }
                let honest_connect_at = ms(2 + sybils as u64).saturating_add(settle);
                for left in 0..honest_count {
                    for (identity, _) in setup.honest.iter().skip(left + 1) {
                        self.schedule_command(
                            honest_connect_at,
                            left,
                            Command::Connect {
                                peer: (*identity).into(),
                            },
                        );
                    }
                }
                let attack_query_at = honest_connect_at
                    .saturating_add(settle)
                    .saturating_add(ms(2));
                // No clean pre-attack baseline exists when Sybils arrive
                // before the honest network forms.
                (honest_connect_at, join_at, attack_query_at)
            }
        };
        for actor in 0..honest_count {
            self.schedule_command(attack_query_at, actor, Command::FindNode { target });
        }
        self.attack_plan = Some(AttackPlan::TargetEclipse {
            target,
            closest_honest_leading_zeros: setup.closest_honest_leading_zeros,
            placements: setup.placements,
            baseline_query_at,
            join_at,
            attack_query_at,
        });
    }

    fn build_sybil_bucket_saturation(&mut self) {
        let bucket_count = match self.config.attack {
            Some(AttackParams::BucketSaturation { bucket_count }) => bucket_count,
            None => 6,
            Some(AttackParams::TargetEclipse { .. }) => {
                panic!("bucket-saturation scenario requires BucketSaturation attack params")
            }
        };
        assert!(self.config.k > 0, "K must be positive");
        assert!(
            (1..=8).contains(&bucket_count),
            "bucket count must be between 1 and 8"
        );
        assert!(
            self.config.nodes > 0,
            "bucket-saturation scenario needs at least one newcomer"
        );
        let setup =
            attack::prepare_bucket_saturation(self.config.k, bucket_count, self.config.nodes);
        let mut actors = vec![ScenarioActor {
            index: 0,
            label: "V1".to_string(),
            identity: setup.victim,
            address: setup.victim_address,
            seed: true,
            initial_online: true,
            role: ScenarioRole::Victim,
        }];
        let sybil_start = actors.len();
        actors.extend(
            setup
                .placements
                .iter()
                .enumerate()
                .map(|(offset, placement)| ScenarioActor {
                    index: sybil_start + offset,
                    label: format!("S{}", offset + 1),
                    identity: placement.identity,
                    address: placement.address,
                    seed: false,
                    initial_online: false,
                    role: ScenarioRole::Sybil,
                }),
        );
        let newcomer_start = actors.len();
        actors.extend(
            setup
                .newcomers
                .iter()
                .enumerate()
                .map(|(offset, (identity, address))| ScenarioActor {
                    index: newcomer_start + offset,
                    label: format!("N{}", offset + 1),
                    identity: *identity,
                    address: *address,
                    seed: false,
                    initial_online: false,
                    role: ScenarioRole::Newcomer,
                }),
        );
        self.actors = actors;

        let sybil_count = setup.placements.len();
        let join_at = ms(1);
        for offset in 0..sybil_count {
            let actor = sybil_start + offset;
            self.schedule_online(join_at, actor, true);
            self.schedule_command(
                join_at.saturating_add(ms(1 + offset as u64)),
                actor,
                Command::Connect {
                    peer: setup.victim.into(),
                },
            );
        }
        let newcomer_phase_at = join_at
            .saturating_add(ms(2 + sybil_count as u64))
            .saturating_add(self.config.latency)
            .saturating_add(ms(1));
        for offset in 0..self.config.nodes {
            let actor = newcomer_start + offset;
            self.schedule_online(newcomer_phase_at, actor, true);
            self.schedule_command(
                newcomer_phase_at.saturating_add(ms(1 + offset as u64)),
                actor,
                Command::Bootstrap {
                    seeds: vec![setup.victim.into()],
                },
            );
        }
        self.attack_plan = Some(AttackPlan::BucketSaturation {
            victim: setup.victim,
            placements: setup.placements,
            bucket_count,
            newcomer_phase_at,
        });
    }

    pub fn actor_identity(&self, index: usize) -> EndpointId {
        self.actors[index].identity
    }

    pub fn peer(&self, index: usize) -> iroh_base::EndpointAddr {
        self.actors[index].identity.into()
    }

    fn schedule_online(&mut self, at: Duration, actor: usize, online: bool) {
        self.actions.push(ScheduledAction {
            at,
            actor,
            action: ActionKind::SetOnline(online),
        });
    }

    fn schedule_command(&mut self, at: Duration, actor: usize, command: Command) {
        self.actions.push(ScheduledAction {
            at,
            actor,
            action: ActionKind::Command(command),
        });
    }

    fn schedule_bootstrap(&mut self, at: Duration, actor: usize, contacts: &[usize]) {
        let command = Command::Bootstrap {
            seeds: contacts.iter().map(|index| self.peer(*index)).collect(),
        };
        self.schedule_command(at, actor, command);
    }

    /// Bring non-seed nodes online one at a time, each bootstrapping from the
    /// initial seed set. Seeds bootstrap among themselves at time zero.
    fn schedule_bootstrap_network(&mut self, first_member: usize, start_at: Duration) {
        let seeds = self.config.seeds;
        for actor in 1..seeds {
            self.schedule_bootstrap(Duration::ZERO, actor, &(0..actor).collect::<Vec<_>>());
        }
        for actor in first_member..self.config.nodes {
            let join_at =
                start_at.saturating_add(scale(self.config.join_interval, actor - first_member));
            self.schedule_online(join_at, actor, true);
            self.schedule_bootstrap(
                join_at.saturating_add(ms(1)),
                actor,
                &(0..seeds).collect::<Vec<_>>(),
            );
        }
    }

    fn build_bootstrap(&mut self) {
        self.schedule_bootstrap_network(self.config.seeds, ms(1));
    }

    fn build_warm_join(&mut self) {
        let nodes = self.config.nodes;
        let seeds = self.config.seeds;
        let founding = ((nodes * 3) / 4).max(seeds + 1).min(nodes);
        self.schedule_bootstrap_network(seeds, ms(1));

        // The first extra node is part of the founding set, not a late joiner.
        if founding <= seeds {
            return;
        }
        let late_start = ms(2)
            .saturating_add(scale(self.config.join_interval, founding - seeds))
            .saturating_add(self.config.settle_pad());
        let referrers: Vec<usize> = (seeds..founding).collect();
        let fallback: Vec<usize> = (0..seeds).collect();
        for (offset, actor) in (founding..nodes).enumerate() {
            let join_at = late_start.saturating_add(scale(self.config.join_interval, offset));
            let pool = if referrers.is_empty() {
                &fallback
            } else {
                &referrers
            };
            let first = pool[offset % pool.len()];
            let second = pool[(offset + 1 + offset / pool.len().max(1)) % pool.len()];
            let contacts = if first == second {
                vec![first]
            } else {
                vec![first, second]
            };
            self.schedule_online(join_at, actor, true);
            self.schedule_bootstrap(join_at.saturating_add(ms(1)), actor, &contacts);
        }
    }

    fn build_churn_rejoin(&mut self) {
        let nodes = self.config.nodes;
        let seeds = self.config.seeds;
        self.schedule_bootstrap_network(seeds, ms(1));
        let build_end = ms(2).saturating_add(scale(self.config.join_interval, nodes - seeds));
        let churn_at = build_end.saturating_add(self.config.settle_pad());
        let rejoin_at = churn_at.saturating_add(ms(20));

        // Keep a minority of non-seed actors alive. The initial bootstrap
        // seeds are deliberately among the churned actors for larger runs.
        let mut survivors: Vec<usize> = (0..nodes).filter(|index| index % 4 == 3).collect();
        if survivors.is_empty() {
            survivors.push(nodes - 1);
        }
        let survivor_set: BTreeSet<usize> = survivors.iter().copied().collect();
        let churned: Vec<usize> = (0..nodes)
            .filter(|index| !survivor_set.contains(index))
            .collect();
        let still_offline_count = (nodes / 10).max(1).min(churned.len().saturating_sub(1));
        let still_offline: BTreeSet<usize> = churned
            .iter()
            .rev()
            .take(still_offline_count)
            .copied()
            .collect();
        let returning: Vec<usize> = churned
            .iter()
            .copied()
            .filter(|index| !still_offline.contains(index))
            .collect();

        for &actor in &churned {
            self.schedule_online(churn_at, actor, false);
        }

        let remembered_non_seeds: Vec<usize> = survivor_set
            .iter()
            .copied()
            .chain(returning.iter().copied())
            .filter(|index| *index >= seeds)
            .collect();

        for (offset, &actor) in returning.iter().enumerate() {
            self.schedule_online(rejoin_at, actor, true);
            let mut contacts = Vec::new();
            if !remembered_non_seeds.is_empty() {
                for step in 0..2 {
                    let candidate =
                        remembered_non_seeds[(offset + step) % remembered_non_seeds.len()];
                    if candidate != actor && !contacts.contains(&candidate) {
                        contacts.push(candidate);
                    }
                }
            }
            if contacts.is_empty() {
                let candidate = survivors[offset % survivors.len()];
                if candidate != actor {
                    contacts.push(candidate);
                }
            }
            // Some returners also try a remembered contact that is still down,
            // exercising timeout and fallback to the live contact.
            if offset % 3 == 0
                && let Some(&offline) = still_offline.iter().next()
                && offline != actor
                && !contacts.contains(&offline)
            {
                contacts.push(offline);
            }
            self.schedule_bootstrap(
                rejoin_at
                    .saturating_add(ms(2))
                    .saturating_add(scale(ms(1), offset % 3)),
                actor,
                &contacts,
            );
        }

        // Once the live membership has settled again, search from every live
        // actor. This makes post-churn convergence measurable separately from
        // the bootstrap queries that repaired the routes.
        let sweep_start = rejoin_at
            .saturating_add(ms(6))
            .saturating_add(self.config.settle_pad().max(ms(120)));
        for (offset, actor) in survivors.iter().chain(returning.iter()).enumerate() {
            self.schedule_command(
                sweep_start.saturating_add(scale(ms(2), offset)),
                *actor,
                Command::FindNode {
                    target: target_for(*actor),
                },
            );
        }
    }

    fn build_query_sweep(&mut self) {
        let nodes = self.config.nodes;
        let seeds = self.config.seeds;
        self.schedule_bootstrap_network(seeds, ms(1));
        let query_start = ms(2)
            .saturating_add(scale(self.config.join_interval, nodes - seeds))
            .saturating_add(self.config.settle_pad());
        for actor in 0..nodes {
            let target = target_for(actor);
            self.schedule_command(
                query_start.saturating_add(scale(ms(2), actor)),
                actor,
                Command::FindNode { target },
            );
        }
    }
}

fn actor_spec(index: usize) -> ScenarioActor {
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(&(index as u64 + 1).to_le_bytes());
    let identity = identity_from_seed(bytes);
    let last_octet = u8::try_from(index + 1).expect("simulation node count fits in an IPv4 octet");
    ScenarioActor {
        index,
        label: format!("N{}", index + 1),
        identity,
        address: IpAddr::V4(Ipv4Addr::new(198, 51, 100, last_octet)),
        seed: false,
        initial_online: false,
        role: ScenarioRole::Member,
    }
}

fn target_for(index: usize) -> Target {
    let mut bytes = [0xa5u8; 32];
    bytes[..8].copy_from_slice(&(0x1000u64 + index as u64).to_le_bytes());
    Target::from(identity_from_seed(bytes))
}

pub struct ScenarioRun {
    pub world: World,
    pub scenario: Scenario,
    pub actor_ids: Vec<ActorId>,
}

impl ScenarioRun {
    pub fn actor_identity_map(&self) -> BTreeMap<ActorId, EndpointId> {
        self.actor_ids
            .iter()
            .enumerate()
            .map(|(index, actor)| (*actor, self.scenario.actors[index].identity))
            .collect()
    }

    pub fn labels(&self) -> BTreeMap<EndpointId, String> {
        self.scenario
            .actors
            .iter()
            .map(|actor| (actor.identity, actor.label.clone()))
            .collect()
    }
}

/// Create the world for a scenario and schedule its actions without running.
pub fn start(scenario: &Scenario) -> Result<ScenarioRun, WorldError> {
    let mut world = World::with_config(scenario.config.world_config());
    world.enable_invariant_checks();
    let mut actor_ids = Vec::with_capacity(scenario.actors.len());
    for actor in &scenario.actors {
        let id = if actor.initial_online {
            world.add_node(actor.identity, actor.address, ms(100))
        } else {
            world.add_node_offline(actor.identity, actor.address, ms(100))
        };
        if actor.role == ScenarioRole::Sybil {
            world.mark_sybil(id)?;
        }
        actor_ids.push(id);
    }
    for action in &scenario.actions {
        let actor = actor_ids[action.actor];
        match &action.action {
            ActionKind::SetOnline(online) => world.set_online(actor, action.at, *online)?,
            ActionKind::Command(command) => world.command(actor, action.at, command.clone())?,
        }
    }
    Ok(ScenarioRun {
        world,
        scenario: scenario.clone(),
        actor_ids,
    })
}

pub fn run(scenario: &Scenario) -> Result<ScenarioRun, WorldError> {
    let mut run = start(scenario)?;
    while run.world.step().is_some() {}
    Ok(run)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryMeasurement {
    pub actor: ActorId,
    pub query: crate::core::QueryId,
    pub target: Target,
    pub completed_at: Duration,
    pub returned: Vec<EndpointId>,
    pub expected: Vec<EndpointId>,
    pub hits: usize,
    pub recall: f64,
    pub top_correct: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvergenceSummary {
    pub queries: Vec<QueryMeasurement>,
    pub mean_recall: f64,
    pub top_correct_fraction: f64,
}

/// Compare every recorded query completion with the true closest live nodes
/// at the end of the run. Use this for scenarios whose live membership is
/// stable while queries complete, such as query sweeps.
pub fn measure_queries(
    world: &World,
    identities: &BTreeMap<ActorId, EndpointId>,
    k: usize,
) -> ConvergenceSummary {
    measure_queries_inner(world, identities, k, false)
}

/// Measure only explicit `FindNode`-style queries, excluding bootstrap
/// self-queries (whose target is the source's own ID).
pub fn measure_find_node_queries(
    world: &World,
    identities: &BTreeMap<ActorId, EndpointId>,
    k: usize,
) -> ConvergenceSummary {
    measure_queries_inner(world, identities, k, true)
}

/// A completed query captured while stepping a world.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryCompletion {
    pub actor: ActorId,
    pub query: crate::core::QueryId,
    pub target: Target,
    pub completed_at: Duration,
    pub returned: Vec<EndpointId>,
}

/// Append every `QueryCompleted` decision in `record` to `out`.
pub fn collect_query_completions(
    record: &super::sim::TraceRecord,
    identities: &BTreeMap<ActorId, EndpointId>,
    out: &mut Vec<QueryCompletion>,
) {
    if !identities.contains_key(&record.actor) {
        return;
    }
    for decision in &record.decisions {
        if let Decision::QueryCompleted {
            query,
            target,
            closest,
        } = decision
        {
            out.push(QueryCompletion {
                actor: record.actor,
                query: *query,
                target: *target,
                completed_at: record.at,
                returned: closest.iter().map(|entry| entry.id).collect(),
            });
        }
    }
}

/// Evaluate captured query completions against the true closest nodes.
pub fn measure_completions(
    identities: &BTreeMap<ActorId, EndpointId>,
    live: &[EndpointId],
    k: usize,
    completions: impl IntoIterator<Item = QueryCompletion>,
    find_node_only: bool,
) -> ConvergenceSummary {
    let mut queries = Vec::new();
    for completion in completions {
        let Some(&actor_identity) = identities.get(&completion.actor) else {
            continue;
        };
        if find_node_only && completion.target == Target::from(actor_identity) {
            continue;
        }
        let expected = closest_of(live, &completion.target, k);
        let returned = completion.returned;
        let expected_set: BTreeSet<EndpointId> = expected.iter().copied().collect();
        let hits = returned
            .iter()
            .filter(|identity| expected_set.contains(*identity))
            .count();
        let recall = if expected.is_empty() {
            1.0
        } else {
            hits as f64 / expected.len() as f64
        };
        let top_correct = returned.first() == expected.first();
        queries.push(QueryMeasurement {
            actor: completion.actor,
            query: completion.query,
            target: completion.target,
            completed_at: completion.completed_at,
            returned,
            expected,
            hits,
            recall,
            top_correct,
        });
    }
    summarize(queries)
}

pub fn live_identities(
    world: &World,
    identities: &BTreeMap<ActorId, EndpointId>,
) -> Vec<EndpointId> {
    identities
        .iter()
        .filter(|(actor, _)| world.is_online(**actor).unwrap_or(false))
        .map(|(_, identity)| *identity)
        .collect()
}

fn measure_queries_inner(
    world: &World,
    identities: &BTreeMap<ActorId, EndpointId>,
    k: usize,
    find_node_only: bool,
) -> ConvergenceSummary {
    let live = live_identities(world, identities);
    let mut completions = Vec::new();
    for record in world.trace() {
        collect_query_completions(record, identities, &mut completions);
    }
    measure_completions(identities, &live, k, completions, find_node_only)
}

fn summarize(queries: Vec<QueryMeasurement>) -> ConvergenceSummary {
    let mean_recall = if queries.is_empty() {
        0.0
    } else {
        queries.iter().map(|query| query.recall).sum::<f64>() / queries.len() as f64
    };
    let top_correct_fraction = if queries.is_empty() {
        0.0
    } else {
        queries.iter().filter(|query| query.top_correct).count() as f64 / queries.len() as f64
    };
    ConvergenceSummary {
        queries,
        mean_recall,
        top_correct_fraction,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SweepSeedResult {
    pub schedule_seed: u64,
    pub queries: usize,
    pub mean_recall: f64,
    pub top_correct_fraction: f64,
    pub settled: bool,
    pub invariant_violations: usize,
    pub events: usize,
    pub completed_at: Duration,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SweepReport {
    pub runs: Vec<SweepSeedResult>,
    pub queries: usize,
    pub mean_recall: f64,
    pub worst_run_recall: f64,
    pub top_correct_fraction: f64,
    pub all_settled: bool,
    pub invariant_violations: usize,
}

/// Run the same scenario once per schedule seed and aggregate convergence.
///
/// The scenario's delivery, latency, churn, and query parameters stay fixed;
/// only the seeded jitter, duplicate/loss draws, and delivery order vary.
pub fn sweep_convergence(
    base: &ScenarioConfig,
    schedule_seeds: &[u64],
) -> Result<SweepReport, WorldError> {
    let mut runs = Vec::with_capacity(schedule_seeds.len());
    let mut scenario = Scenario::build(base.kind, base.clone());
    for &seed in schedule_seeds {
        scenario.config.schedule_seed = seed;
        let run = run(&scenario)?;
        let identities = run.actor_identity_map();
        let summary = measure_find_node_queries(&run.world, &identities, scenario.config.k);
        let queries = summary.queries.len();
        runs.push(SweepSeedResult {
            schedule_seed: seed,
            queries,
            mean_recall: if queries == 0 {
                0.0
            } else {
                summary.mean_recall
            },
            top_correct_fraction: if queries == 0 {
                0.0
            } else {
                summary.top_correct_fraction
            },
            settled: run.world.is_quiescent(),
            invariant_violations: run.world.violations().len(),
            events: run.world.trace().len(),
            completed_at: run.world.now(),
        });
    }

    let queries: usize = runs.iter().map(|run| run.queries).sum();
    let mean_recall = if queries == 0 {
        0.0
    } else {
        runs.iter()
            .map(|run| run.mean_recall * run.queries as f64)
            .sum::<f64>()
            / queries as f64
    };
    let worst_run_recall = runs
        .iter()
        .map(|run| run.mean_recall)
        .fold(1.0_f64, f64::min);
    let top_correct_fraction = if queries == 0 {
        0.0
    } else {
        runs.iter()
            .map(|run| run.top_correct_fraction * run.queries as f64)
            .sum::<f64>()
            / queries as f64
    };
    Ok(SweepReport {
        all_settled: runs.iter().all(|run| run.settled),
        invariant_violations: runs.iter().map(|run| run.invariant_violations).sum(),
        runs,
        queries,
        mean_recall,
        worst_run_recall,
        top_correct_fraction,
    })
}

pub fn closest_of(nodes: &[EndpointId], target: &Target, k: usize) -> Vec<EndpointId> {
    let mut ranked: Vec<(Distance, EndpointId)> = nodes
        .iter()
        .copied()
        .map(|node| (Target::from(node).distance_to(target), node))
        .collect();
    ranked.sort_unstable_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    ranked.into_iter().take(k).map(|(_, node)| node).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(kind: ScenarioKind, nodes: usize) -> ScenarioConfig {
        let mut config = ScenarioConfig::new(kind, nodes, 3);
        config.latency = ms(2);
        config.jitter = ms(1);
        config.schedule_seed = 11;
        config.request_timeout = ms(40);
        config.k = 6;
        config.alpha = 3;
        config.join_interval = ms(2);
        config
    }

    fn assert_clean(run: &ScenarioRun) {
        assert!(
            run.world.violations().is_empty(),
            "invariant violations: {:#?}",
            run.world.violations()
        );
        assert!(
            run.world.snapshot().pending_events == 0,
            "world did not settle"
        );
        for actor in &run.actor_ids {
            assert!(
                run.world
                    .core(*actor)
                    .unwrap()
                    .snapshot()
                    .queries
                    .is_empty()
            );
        }
    }

    #[test]
    fn maintenance_poll_drives_core_bucket_refresh_and_pings() {
        use crate::core::{Input, RequestKind};

        let mut config = config(ScenarioKind::Bootstrap, 4);
        config.jitter = Duration::ZERO;
        config.schedule_seed = 0;
        config.request_timeout = ms(100);
        config.maintenance_poll = Some(MaintenancePoll {
            interval: Duration::from_secs(60),
            until: Duration::from_secs(20 * 60),
        });
        let scenario = Scenario::build(ScenarioKind::Bootstrap, config);
        let maintenance_actions = scenario
            .actions
            .iter()
            .filter(|action| matches!(action.action, ActionKind::Command(Command::Maintain)))
            .count();
        assert_eq!(maintenance_actions, 4 * 20);

        let run = run(&scenario).unwrap();
        assert_clean(&run);
        let trace = run.world.trace();
        let inputs = trace
            .iter()
            .filter(|record| matches!(record.input, Input::Command(Command::Maintain)))
            .count();
        assert!(inputs >= 4 * 20, "online actors should issue their polls");
        let bucket_refreshes = trace
            .iter()
            .flat_map(|record| record.decisions.iter())
            .filter(|decision| matches!(decision, Decision::BucketRefreshStarted { .. }))
            .count();
        assert!(
            bucket_refreshes > 0,
            "the maintenance polls should start bucket refresh queries"
        );
        assert!(
            trace
                .iter()
                .any(|record| record.decisions.iter().any(|decision| matches!(
                    decision,
                    Decision::RequestStarted {
                        kind: RequestKind::Ping,
                        ..
                    }
                )))
        );
        assert!(run.world.now() >= Duration::from_secs(20 * 60));
    }

    #[test]
    fn bootstrap_scenario_runs_concurrently_and_settles_cleanly() {
        let scenario =
            Scenario::build(ScenarioKind::Bootstrap, config(ScenarioKind::Bootstrap, 16));
        let run = run(&scenario).unwrap();
        assert_clean(&run);
        for (index, actor) in run.actor_ids.iter().enumerate() {
            assert!(
                run.world.is_online(*actor).unwrap(),
                "actor {index} never came online"
            );
        }
        let joins: Vec<Duration> = scenario
            .actions
            .iter()
            .filter(|action| {
                matches!(
                    action.action,
                    ActionKind::Command(Command::Bootstrap { .. })
                )
            })
            .map(|action| action.at)
            .collect();
        assert!(joins.windows(2).any(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn warm_join_bootstraps_late_nodes_from_non_seed_members() {
        let scenario = Scenario::build(ScenarioKind::WarmJoin, config(ScenarioKind::WarmJoin, 20));
        let seeds = scenario.config.seeds;
        let bootstrap_contacts: Vec<Vec<usize>> = scenario
            .actions
            .iter()
            .filter_map(|action| match &action.action {
                ActionKind::Command(Command::Bootstrap { seeds }) => Some(
                    seeds
                        .iter()
                        .map(|peer| {
                            scenario
                                .actors
                                .iter()
                                .position(|actor| actor.identity == peer.id)
                                .unwrap()
                        })
                        .collect(),
                ),
                _ => None,
            })
            .collect();
        assert!(
            bootstrap_contacts
                .iter()
                .skip(seeds.saturating_sub(1))
                .any(|contacts| contacts.iter().all(|index| *index >= seeds))
        );
        let run = run(&scenario).unwrap();
        assert_clean(&run);
        assert!(
            run.actor_ids
                .iter()
                .all(|actor| run.world.is_online(*actor).unwrap())
        );
    }

    #[test]
    fn churn_rejoin_uses_remembered_peers_and_survives_invariants() {
        let scenario = Scenario::build(
            ScenarioKind::ChurnRejoin,
            config(ScenarioKind::ChurnRejoin, 20),
        );
        let run = run(&scenario).unwrap();
        assert_clean(&run);

        let still_offline = run
            .actor_ids
            .iter()
            .enumerate()
            .filter(|(index, actor)| {
                !run.scenario.actors[*index].initial_online
                    && !run.world.is_online(**actor).unwrap()
            })
            .count();
        assert!(
            still_offline >= 1,
            "scenario should retain an offline contact"
        );
        let online = run
            .actor_ids
            .iter()
            .filter(|actor| run.world.is_online(**actor).unwrap())
            .count();
        assert!(online > scenario.config.nodes / 2);

        let offline_events = run
            .world
            .trace()
            .iter()
            .filter(|record| {
                record.decisions.iter().any(|decision| {
                    matches!(
                        decision,
                        Decision::DialTimedOut { .. } | Decision::RequestTimedOut { .. }
                    )
                })
            })
            .count();
        assert!(
            offline_events > 0,
            "remembered offline contacts should time out"
        );

        let identities = run.actor_identity_map();
        let summary = measure_queries(&run.world, &identities, scenario.config.k);
        let live_sweep_targets: BTreeSet<Target> = run
            .actor_ids
            .iter()
            .enumerate()
            .filter(|(_, actor)| run.world.is_online(**actor).unwrap())
            .map(|(index, _)| target_for(index))
            .collect();
        let sweep: Vec<_> = summary
            .queries
            .iter()
            .filter(|measurement| live_sweep_targets.contains(&measurement.target))
            .collect();
        assert_eq!(sweep.len(), online);
        let mean_recall = sweep
            .iter()
            .map(|measurement| measurement.recall)
            .sum::<f64>()
            / sweep.len() as f64;
        assert!(
            mean_recall >= 0.75,
            "post-churn mean recall was {mean_recall}: {sweep:#?}"
        );
    }

    #[test]
    fn query_sweep_reaches_the_true_closest_nodes_under_jitter() {
        let scenario = Scenario::build(
            ScenarioKind::QuerySweep,
            config(ScenarioKind::QuerySweep, 20),
        );
        let run = run(&scenario).unwrap();
        assert_clean(&run);
        let identities = run.actor_identity_map();
        let summary = measure_queries(&run.world, &identities, scenario.config.k);
        let sweep_targets: BTreeSet<Target> = (0..scenario.config.nodes).map(target_for).collect();
        let sweep: Vec<_> = summary
            .queries
            .iter()
            .filter(|measurement| sweep_targets.contains(&measurement.target))
            .collect();
        assert_eq!(sweep.len(), scenario.config.nodes);
        let mean_recall = sweep
            .iter()
            .map(|measurement| measurement.recall)
            .sum::<f64>()
            / sweep.len() as f64;
        let top_correct = sweep
            .iter()
            .filter(|measurement| measurement.top_correct)
            .count() as f64
            / sweep.len() as f64;
        assert!(
            mean_recall >= 0.8,
            "mean recall was {mean_recall}: {sweep:#?}"
        );
        assert!(
            top_correct >= 0.8,
            "top candidate was correct for {top_correct}: {sweep:#?}"
        );
    }

    #[test]
    fn schedule_seed_sweep_reports_convergence_and_reproducibility() {
        let mut sweep_config = config(ScenarioKind::QuerySweep, 20);
        sweep_config.jitter = ms(4);
        sweep_config.schedule_seed = 0;
        let seeds = [0, 1, 2, 3, 4];
        let report = sweep_convergence(&sweep_config, &seeds).unwrap();

        assert!(report.all_settled, "{report:#?}");
        assert_eq!(report.invariant_violations, 0);
        assert_eq!(report.queries, seeds.len() * sweep_config.nodes);
        assert!(
            report
                .runs
                .iter()
                .all(|run| run.queries == sweep_config.nodes)
        );
        assert!(
            report.worst_run_recall >= 0.8,
            "worst schedule recall was {}: {report:#?}",
            report.worst_run_recall
        );
        assert!(
            report.mean_recall >= 0.85,
            "mean schedule recall was {}: {report:#?}",
            report.mean_recall
        );

        let replay = sweep_convergence(&sweep_config, &[seeds[0]]).unwrap();
        assert_eq!(replay.runs[0].events, report.runs[0].events);
        assert_eq!(replay.runs[0].mean_recall, report.runs[0].mean_recall);
        assert_eq!(replay.runs[0].completed_at, report.runs[0].completed_at);
    }

    #[test]
    fn lossy_asymmetric_sweep_still_terminates_without_violations() {
        let mut sweep_config = config(ScenarioKind::QuerySweep, 12);
        sweep_config.jitter = ms(2);
        sweep_config.reply_delay = ms(3);
        sweep_config.loss_per_mille = 100;
        sweep_config.duplicate_per_mille = 100;
        let report = sweep_convergence(&sweep_config, &[7, 8, 9]).unwrap();
        assert!(report.all_settled, "{report:#?}");
        assert_eq!(report.invariant_violations, 0);
        assert_eq!(report.queries, 3 * sweep_config.nodes);
    }

    #[test]
    fn schedule_seeds_reproduce_or_vary_the_whole_run() {
        let first = config(ScenarioKind::WarmJoin, 16);
        let a = run(&Scenario::build(ScenarioKind::WarmJoin, first.clone())).unwrap();
        let b = run(&Scenario::build(ScenarioKind::WarmJoin, first)).unwrap();
        assert_eq!(a.world.trace(), b.world.trace());

        let mut other = config(ScenarioKind::WarmJoin, 16);
        other.schedule_seed = 99;
        let c = run(&Scenario::build(ScenarioKind::WarmJoin, other)).unwrap();
        assert_ne!(a.world.trace(), c.world.trace());
        assert_clean(&a);
        assert_clean(&c);
    }
}
