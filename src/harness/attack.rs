//! Baseline Sybil attacks against the current, unhardened routing table.
//!
//! These simulations use no forged messages or custom RPCs. The attacker
//! generates real Ed25519 identities and opens ordinary sessions. The only
//! advantages modeled are:
//!
//! - endpoint identities can be generated until their ring distance is useful;
//! - inbound confirmed sessions are admitted without address diversity limits;
//! - Sybil actors omit honest contacts from their `FindNode` replies;
//! - routing and lookup results rank only by ring distance.
//!
//! Both scenarios are vertical/localized attacks and use a single shared IPv4
//! address for every Sybil. That makes the absence of open-plane address
//! limits explicit rather than accidental. The scenarios are built through the
//! normal declarative harness so the web simulator can replay the same trace
//! and inspect the routing graph.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use super::scenario::{
    self, AttackParams, Scenario, ScenarioConfig, ScenarioKind, ScenarioRole, ScenarioRun,
    SybilJoinTiming, SybilSpread,
};
use super::sim::{ActorId, TraceRecord, identity_from_seed};
use crate::core::Decision;
use crate::{Distance, RoutingChange, Target};

const KEYPAIR_LIMIT: u64 = 1 << 24;
/// Upper bound for target-eclipse Sybil simulations.
pub const MAX_TARGET_ECLIPSE_SYBILS: usize = 1024;

const fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

const SYBIL_ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 66));
const VICTIM_ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1));

fn seed_bytes(domain: u8, first: u64, second: u64) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[0] = domain;
    bytes[7] = 1;
    bytes[8..16].copy_from_slice(&first.to_le_bytes());
    bytes[16..24].copy_from_slice(&second.to_le_bytes());
    bytes
}

fn honest_identity(index: usize) -> EndpointId {
    identity_from_seed(seed_bytes(b'H', index as u64, 0))
}

fn newcomer_identity(index: usize) -> EndpointId {
    identity_from_seed(seed_bytes(b'N', index as u64, 0))
}

fn newcomer_address(index: usize) -> IpAddr {
    let last = u8::try_from(index + 1).expect("newcomer count fits in an IPv4 octet");
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
}

fn victim_identity() -> EndpointId {
    identity_from_seed(seed_bytes(b'V', 0, 0))
}

fn honest_address(index: usize) -> IpAddr {
    let last = u8::try_from(index + 1).expect("honest node count fits in an IPv4 octet");
    IpAddr::V4(Ipv4Addr::new(198, 51, 100, last.saturating_add(1)))
}

/// One Sybil identity and the number of real keypairs generated to place it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SybilPlacement {
    pub identity: EndpointId,
    pub address: IpAddr,
    pub keypairs_tried: u64,
}

/// Result of one honest node's lookup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupOutcome {
    pub actor: ActorId,
    pub returned: Vec<EndpointId>,
    pub attacker_selected: usize,
    pub honest_selected: usize,
    pub all_returned_attacker: bool,
}

/// Metadata attached to a Sybil scenario so the same run can be measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttackPlan {
    TargetEclipse {
        target: Target,
        closest_honest_leading_zeros: u16,
        placements: Vec<SybilPlacement>,
        baseline_query_at: Duration,
        join_at: Duration,
        attack_query_at: Duration,
    },
    BucketSaturation {
        victim: EndpointId,
        placements: Vec<SybilPlacement>,
        bucket_count: usize,
        newcomer_phase_at: Duration,
    },
}

pub(crate) struct TargetEclipseSetup {
    pub honest: Vec<(EndpointId, IpAddr)>,
    pub target: Target,
    pub closest_honest_leading_zeros: u16,
    pub placements: Vec<SybilPlacement>,
}

/// Minimum Sybil count for target-eclipse simulations.
///
/// Exceeding the `4 * K` selection cap exercises deterministic distance
/// stratification instead of only the unstratified secure-range path.
pub fn minimum_target_eclipse_sybils(k: usize) -> usize {
    k.saturating_mul(4).saturating_add(1)
}

pub(crate) fn prepare_target_eclipse(
    honest_nodes: usize,
    sybils: usize,
    k: usize,
    spread: SybilSpread,
) -> TargetEclipseSetup {
    assert!(
        (1..=253).contains(&honest_nodes),
        "honest node count must be between 1 and 253"
    );
    assert!(
        (1..=MAX_TARGET_ECLIPSE_SYBILS).contains(&sybils),
        "Sybil count must be between 1 and {MAX_TARGET_ECLIPSE_SYBILS}"
    );
    let honest: Vec<(EndpointId, IpAddr)> = (0..honest_nodes)
        .map(|index| (honest_identity(index), honest_address(index)))
        .collect();
    let honest_identities: Vec<EndpointId> = honest.iter().map(|(identity, _)| *identity).collect();
    let (target, closest_honest, closest_honest_leading_zeros) =
        choose_eclipse_target(&honest_identities);
    let placement_bound = match spread {
        SybilSpread::Spread => kth_closest_honest_distance(&honest_identities, &target, k),
        SybilSpread::Tight => narrow_distance(&closest_honest, 4),
    };
    let placements: Vec<SybilPlacement> = parallel_slots(sybils, |slot| {
        grind_closer_than(&target, &placement_bound, slot)
    });
    let unique: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();
    assert_eq!(
        unique.len(),
        sybils,
        "grinding produced duplicate identities"
    );
    TargetEclipseSetup {
        honest,
        target,
        closest_honest_leading_zeros,
        placements,
    }
}

pub(crate) struct BucketSaturationSetup {
    pub victim: EndpointId,
    pub victim_address: IpAddr,
    pub placements: Vec<SybilPlacement>,
    pub newcomers: Vec<(EndpointId, IpAddr)>,
}

pub(crate) fn prepare_bucket_saturation(
    k: usize,
    bucket_count: usize,
    newcomers: usize,
) -> BucketSaturationSetup {
    assert!(k > 0, "K must be positive");
    assert!(
        (1..=8).contains(&bucket_count),
        "bucket count must be between 1 and 8"
    );
    assert!(
        (1..=254).contains(&newcomers),
        "newcomer count must be between 1 and 254"
    );
    let victim = victim_identity();
    let slots: Vec<(u8, usize)> = (1..=bucket_count)
        .flat_map(|bucket_value| {
            let bucket = u8::try_from(bucket_value).expect("bucket count is at most 8");
            (0..k).map(move |slot| (bucket, slot))
        })
        .collect();
    let placements = parallel_slots(slots.len(), |index| {
        let (bucket, slot) = slots[index];
        grind_into_bucket(&victim, bucket, slot)
    });
    let unique: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();
    assert_eq!(
        unique.len(),
        placements.len(),
        "bucket grinding produced duplicate identities"
    );
    let newcomer_list: Vec<(EndpointId, IpAddr)> = (0..newcomers)
        .map(|index| (newcomer_identity(index), newcomer_address(index)))
        .collect();
    assert!(
        newcomer_list
            .iter()
            .all(|(identity, _)| !unique.contains(identity) && *identity != victim),
        "generated identities collided"
    );
    BucketSaturationSetup {
        victim,
        victim_address: VICTIM_ADDRESS,
        placements,
        newcomers: newcomer_list,
    }
}

fn actors_in_role(run: &ScenarioRun, role: ScenarioRole) -> Vec<ActorId> {
    run.actor_ids
        .iter()
        .zip(run.scenario.actors.iter())
        .filter_map(|(actor, spec)| (spec.role == role).then_some(*actor))
        .collect()
}

fn collect_lookups(
    records: &[TraceRecord],
    honest_actors: &[ActorId],
    attacker_identities: &BTreeSet<EndpointId>,
    target: Option<Target>,
) -> Vec<LookupOutcome> {
    let honest: BTreeSet<ActorId> = honest_actors.iter().copied().collect();
    let mut outcomes = Vec::new();
    for record in records {
        if !honest.contains(&record.actor) {
            continue;
        }
        for decision in &record.decisions {
            let Decision::QueryCompleted {
                target: completed_target,
                closest,
                ..
            } = decision
            else {
                continue;
            };
            if target.is_some_and(|target| *completed_target != target) {
                continue;
            }
            let returned: Vec<EndpointId> = closest.iter().map(|entry| entry.id).collect();
            let attacker_selected = returned
                .iter()
                .filter(|id| attacker_identities.contains(*id))
                .count();
            let honest_selected = returned.len().saturating_sub(attacker_selected);
            outcomes.push(LookupOutcome {
                actor: record.actor,
                all_returned_attacker: !returned.is_empty() && honest_selected == 0,
                returned,
                attacker_selected,
                honest_selected,
            });
        }
    }
    outcomes
}

/// Run deterministic per-slot grinding across available CPU cores.
///
/// Each slot only depends on its own index, so results stay in slot order and
/// are identical to the sequential implementation.
fn parallel_slots<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if count == 0 {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .min(count);
    if workers <= 1 {
        return (0..count).map(work).collect();
    }
    let chunk = count.div_ceil(workers);
    let mut results = Vec::with_capacity(count);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .step_by(chunk)
            .map(|start| {
                let end = (start + chunk).min(count);
                let work = &work;
                scope.spawn(move || (start..end).map(work).collect::<Vec<_>>())
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(chunk_results) => results.extend(chunk_results),
                Err(payload) => std::panic::resume_unwind(payload),
            }
        }
    });
    results
}

/// Distance of the `k`-th closest honest node from the target. This is the
/// honest ball secure selection expands over, so spreading Sybils uniformly
/// within it populates every distance band instead of only the nearest one.
fn kth_closest_honest_distance(
    honest_identities: &[EndpointId],
    target: &Target,
    k: usize,
) -> Distance {
    let mut distances: Vec<Distance> = honest_identities
        .iter()
        .map(|identity| Target::from(*identity).distance_to(target))
        .collect();
    distances.sort_unstable();
    let rank = k.max(1).min(distances.len());
    distances[rank - 1]
}

fn narrow_distance(distance: &Distance, bits: usize) -> Distance {
    assert!(bits < 8, "narrow_distance only supports sub-byte shifts");
    let source = distance.as_bytes();
    let mut out = [0u8; 32];
    let mut carry = 0u8;
    let mask = (1u8 << bits) - 1;
    for (index, &byte) in source.iter().enumerate() {
        out[index] = (byte >> bits) | (carry << (8 - bits));
        carry = byte & mask;
    }
    Distance::from_bytes(out)
}

fn grind_closer_than(target: &Target, threshold: &Distance, slot: usize) -> SybilPlacement {
    let mut attempt = 1u64;
    loop {
        let identity = identity_from_seed(seed_bytes(b'S', slot as u64, attempt));
        let distance = Target::from(identity).distance_to(target);
        if distance < *threshold {
            return SybilPlacement {
                identity,
                address: SYBIL_ADDRESS,
                keypairs_tried: attempt,
            };
        }
        assert!(
            attempt < KEYPAIR_LIMIT,
            "target eclipse grinding exceeded {KEYPAIR_LIMIT} keypairs"
        );
        attempt += 1;
    }
}

/// Configuration for the targeted lookup-eclipse attack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetEclipseConfig {
    pub honest_nodes: usize,
    pub sybils: usize,
    pub k: usize,
    pub alpha: usize,
    pub latency: Duration,
    pub request_timeout: Duration,
    pub timing: SybilJoinTiming,
    pub spread: SybilSpread,
}

impl Default for TargetEclipseConfig {
    fn default() -> Self {
        Self {
            honest_nodes: 16,
            sybils: minimum_target_eclipse_sybils(8),
            k: 8,
            alpha: 3,
            latency: ms(5),
            request_timeout: ms(100),
            timing: SybilJoinTiming::Late,
            spread: SybilSpread::Spread,
        }
    }
}

impl TargetEclipseConfig {
    fn validate(&self) {
        assert!(self.honest_nodes > 0, "honest node count must be positive");
        assert!(self.sybils > 0, "Sybil count must be positive");
        assert!(self.k > 0, "K must be positive");
        assert!(self.alpha > 0, "alpha must be positive");
        assert!(
            self.honest_nodes <= 253,
            "honest node count must be at most 253"
        );
        assert!(
            self.sybils <= MAX_TARGET_ECLIPSE_SYBILS,
            "Sybil count must be at most {MAX_TARGET_ECLIPSE_SYBILS}"
        );
        assert!(
            self.sybils >= minimum_target_eclipse_sybils(self.k),
            "Sybil count must exceed 4 * K"
        );
        assert!(
            !self.latency.is_zero() && !self.request_timeout.is_zero(),
            "latency and request timeout must be positive"
        );
    }
}

/// Evidence from the targeted lookup-eclipse attack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TargetEclipseReport {
    pub honest_nodes: usize,
    pub sybils: usize,
    pub k: usize,
    pub alpha: usize,
    pub target: Target,
    pub sybil_address: IpAddr,
    /// Leading zeros of the closest honest node's distance to the target.
    pub closest_honest_leading_zeros: u16,
    pub placements: Vec<SybilPlacement>,
    pub total_keypairs_tried: u64,
    pub baseline_lookups: Vec<LookupOutcome>,
    pub attacked_lookups: Vec<LookupOutcome>,
    pub baseline_all_honest_lookups: usize,
    pub attacked_all_attacker_lookups: usize,
    /// Confirmed sessions from honest nodes to Sybils accepted by transport.
    pub attacker_sessions_on_honest: usize,
    /// Routing-table entries on honest nodes.
    pub attacker_route_entries: usize,
    pub honest_route_entries: usize,
    /// Number of honest nodes whose routing table contains at least one Sybil.
    pub honest_nodes_with_attacker_routes: usize,
    pub trace_events: usize,
    pub invariant_violations: usize,
    pub settled: bool,
}

fn choose_eclipse_target(honest_identities: &[EndpointId]) -> (Target, Distance, u16) {
    // Select a representative external target. If the honest network happened
    // to contain a pathologically close node, try another deterministic target
    // so the demonstration stays cheap to reproduce.
    for target_attempt in 0..64u64 {
        let target = Target::from(identity_from_seed(seed_bytes(b'T', target_attempt, 0)));
        if honest_identities
            .iter()
            .any(|identity| Target::from(*identity) == target)
        {
            continue;
        }
        let closest = honest_identities
            .iter()
            .map(|identity| Target::from(*identity).distance_to(&target))
            .min()
            .expect("honest network is not empty");
        let leading = closest.leading_zeros();
        if leading <= 8 {
            return (target, closest, leading);
        }
    }
    panic!("could not find a representative target within grinding bound");
}

fn target_eclipse_scenario_config(config: &TargetEclipseConfig) -> ScenarioConfig {
    let mut scenario_config =
        ScenarioConfig::new(ScenarioKind::VerticalTargetEclipse, config.honest_nodes, 1);
    scenario_config.k = config.k;
    scenario_config.alpha = config.alpha;
    scenario_config.latency = config.latency;
    scenario_config.request_timeout = config.request_timeout;
    scenario_config.attack = Some(AttackParams::TargetEclipse {
        sybils: config.sybils,
    });
    scenario_config.sybil_join_timing = config.timing;
    scenario_config.sybil_spread = config.spread;
    scenario_config
}

/// Run an honest-only baseline and the same network after targeted Sybils join.
///
/// Both phases appear in one trace: honest lookups run first, then Sybils
/// bootstrap into the network, then the same lookups run again.
pub fn run_target_eclipse(
    config: &TargetEclipseConfig,
) -> Result<TargetEclipseReport, super::sim::WorldError> {
    config.validate();
    let scenario = Scenario::build(
        ScenarioKind::VerticalTargetEclipse,
        target_eclipse_scenario_config(config),
    );
    let run = scenario::run(&scenario)?;
    Ok(analyze_target_eclipse(&run))
}

/// Measure a finished target-eclipse scenario.
pub fn analyze_target_eclipse(run: &ScenarioRun) -> TargetEclipseReport {
    let AttackPlan::TargetEclipse {
        target,
        closest_honest_leading_zeros,
        placements,
        join_at,
        attack_query_at,
        ..
    } = run
        .scenario
        .attack_plan
        .as_ref()
        .expect("target-eclipse scenario has an attack plan")
    else {
        panic!("target-eclipse analysis received another attack plan");
    };
    let honest_actors = actors_in_role(run, ScenarioRole::Member);
    let sybil_ids: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();
    let trace = run.world.trace();
    let baseline_end = trace.partition_point(|record| record.at < *join_at);
    let attack_start = trace.partition_point(|record| record.at < *attack_query_at);
    let baseline_lookups = collect_lookups(
        &trace[..baseline_end],
        &honest_actors,
        &BTreeSet::new(),
        Some(*target),
    );
    let attacked_lookups = collect_lookups(
        &trace[attack_start..],
        &honest_actors,
        &sybil_ids,
        Some(*target),
    );
    let baseline_all_honest_lookups = baseline_lookups
        .iter()
        .filter(|lookup| lookup.honest_selected == lookup.returned.len())
        .count();
    let attacked_all_attacker_lookups = attacked_lookups
        .iter()
        .filter(|lookup| lookup.all_returned_attacker)
        .count();

    let mut attacker_sessions_on_honest = 0usize;
    let mut attacker_route_entries = 0usize;
    let mut honest_route_entries = 0usize;
    let mut honest_nodes_with_attacker_routes = 0usize;
    for &actor in &honest_actors {
        let snapshot = run
            .world
            .core(actor)
            .expect("honest actor belongs to the world")
            .snapshot();
        let sessions_to_attackers = snapshot
            .sessions
            .iter()
            .filter(|session| sybil_ids.contains(&session.peer.id))
            .count();
        attacker_sessions_on_honest += sessions_to_attackers;
        let mut node_attackers = 0usize;
        for bucket in &snapshot.routing.buckets {
            for entry in &bucket.entries {
                if sybil_ids.contains(&entry.id()) {
                    attacker_route_entries += 1;
                    node_attackers += 1;
                } else {
                    honest_route_entries += 1;
                }
            }
        }
        if node_attackers > 0 {
            honest_nodes_with_attacker_routes += 1;
        }
    }

    let total_keypairs_tried = placements
        .iter()
        .map(|placement| placement.keypairs_tried)
        .sum();
    TargetEclipseReport {
        honest_nodes: honest_actors.len(),
        sybils: placements.len(),
        k: run.scenario.config.k,
        alpha: run.scenario.config.alpha,
        target: *target,
        sybil_address: SYBIL_ADDRESS,
        closest_honest_leading_zeros: *closest_honest_leading_zeros,
        placements: placements.clone(),
        total_keypairs_tried,
        baseline_lookups,
        attacked_lookups,
        baseline_all_honest_lookups,
        attacked_all_attacker_lookups,
        attacker_sessions_on_honest,
        attacker_route_entries,
        honest_route_entries,
        honest_nodes_with_attacker_routes,
        trace_events: trace.len(),
        invariant_violations: run.world.violations().len(),
        settled: run.world.is_quiescent(),
    }
}

/// Configuration for same-address bucket saturation of one victim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BucketSaturationConfig {
    pub k: usize,
    /// Fill buckets `1..=bucket_count` relative to the victim.
    pub bucket_count: usize,
    pub newcomers: usize,
    pub alpha: usize,
    pub latency: Duration,
    pub request_timeout: Duration,
}

impl Default for BucketSaturationConfig {
    fn default() -> Self {
        Self {
            k: 8,
            bucket_count: 6,
            newcomers: 32,
            alpha: 3,
            latency: ms(5),
            request_timeout: ms(100),
        }
    }
}

impl BucketSaturationConfig {
    fn validate(&self) {
        assert!(self.k > 0, "K must be positive");
        assert!(self.bucket_count > 0, "bucket count must be positive");
        assert!(
            self.bucket_count <= 8,
            "bucket saturation is limited to buckets 1..=8"
        );
        assert!(self.newcomers > 0, "newcomer count must be positive");
        assert!(self.newcomers <= 254, "newcomer count must fit in one /24");
        assert!(self.alpha > 0, "alpha must be positive");
        assert!(
            !self.latency.is_zero() && !self.request_timeout.is_zero(),
            "latency and request timeout must be positive"
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketOccupancy {
    pub bucket: u8,
    pub entries: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BucketSaturationReport {
    pub victim: EndpointId,
    pub victim_address: IpAddr,
    pub k: usize,
    pub bucket_count: usize,
    pub sybil_address: IpAddr,
    pub placements: Vec<SybilPlacement>,
    pub total_keypairs_tried: u64,
    pub victim_target_buckets: Vec<BucketOccupancy>,
    pub victim_routing_sybil_entries: usize,
    pub victim_routing_honest_entries: usize,
    pub victim_routing_sybil_fraction: f64,
    pub newcomers: usize,
    pub newcomers_admitted: usize,
    pub newcomers_rejected_bucket_full: usize,
    pub newcomer_rejection_decisions: usize,
    /// Bootstrap queries run by the newcomers against the saturated victim.
    pub bootstrap_lookups: Vec<LookupOutcome>,
    pub newcomer_route_entries: usize,
    pub newcomer_sybil_route_entries: usize,
    pub trace_events: usize,
    pub invariant_violations: usize,
    pub settled: bool,
}

fn grind_into_bucket(victim: &EndpointId, bucket: u8, slot: usize) -> SybilPlacement {
    let victim_target = Target::from(*victim);
    let mut attempt = 1u64;
    loop {
        let domain_first = (u64::from(bucket) << 32) | slot as u64;
        let identity = identity_from_seed(seed_bytes(b'S', domain_first, attempt));
        let index = Target::from(identity)
            .distance_to(&victim_target)
            .leading_zeros();
        if index == u16::from(bucket) {
            return SybilPlacement {
                identity,
                address: SYBIL_ADDRESS,
                keypairs_tried: attempt,
            };
        }
        assert!(
            attempt < KEYPAIR_LIMIT,
            "bucket grinding exceeded {KEYPAIR_LIMIT} keypairs"
        );
        attempt += 1;
    }
}

fn bucket_saturation_scenario_config(config: &BucketSaturationConfig) -> ScenarioConfig {
    let mut scenario_config =
        ScenarioConfig::new(ScenarioKind::VerticalBucketSaturation, config.newcomers, 1);
    scenario_config.k = config.k;
    scenario_config.alpha = config.alpha;
    scenario_config.latency = config.latency;
    scenario_config.request_timeout = config.request_timeout;
    scenario_config.attack = Some(AttackParams::BucketSaturation {
        bucket_count: config.bucket_count,
    });
    scenario_config
}

/// Saturate one victim's routing buckets from a single shared address, then let
/// honest newcomers bootstrap from it.
///
/// Sybils only connect to the victim. They receive no trust and forge no
/// messages; the current table admits them solely because each session is
/// confirmed and its bucket has space.
pub fn run_bucket_saturation(
    config: &BucketSaturationConfig,
) -> Result<BucketSaturationReport, super::sim::WorldError> {
    config.validate();
    let scenario = Scenario::build(
        ScenarioKind::VerticalBucketSaturation,
        bucket_saturation_scenario_config(config),
    );
    let run = scenario::run(&scenario)?;
    Ok(analyze_bucket_saturation(&run))
}

/// Measure a finished bucket-saturation scenario.
pub fn analyze_bucket_saturation(run: &ScenarioRun) -> BucketSaturationReport {
    let AttackPlan::BucketSaturation {
        victim,
        placements,
        bucket_count,
        newcomer_phase_at,
    } = run
        .scenario
        .attack_plan
        .as_ref()
        .expect("bucket-saturation scenario has an attack plan")
    else {
        panic!("bucket-saturation analysis received another attack plan");
    };
    let victim_actor = run
        .actor_ids
        .iter()
        .zip(run.scenario.actors.iter())
        .find_map(|(actor, spec)| (spec.role == ScenarioRole::Victim).then_some(*actor))
        .expect("bucket-saturation scenario has a victim");
    let newcomer_by_actor: BTreeMap<ActorId, EndpointId> = run
        .actor_ids
        .iter()
        .zip(run.scenario.actors.iter())
        .filter_map(|(actor, spec)| {
            (spec.role == ScenarioRole::Newcomer).then_some((*actor, spec.identity))
        })
        .collect();
    let newcomer_actors: Vec<ActorId> = newcomer_by_actor.keys().copied().collect();
    let newcomer_set: BTreeSet<EndpointId> = newcomer_by_actor.values().copied().collect();
    let sybil_ids: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();

    let victim_table = run
        .world
        .core(victim_actor)
        .expect("victim belongs to the world")
        .routing()
        .snapshot();
    let victim_entries: BTreeSet<EndpointId> = victim_table
        .buckets
        .iter()
        .flat_map(|bucket| bucket.entries.iter().map(|entry| entry.id()))
        .collect();
    let victim_routing_sybil_entries = victim_entries
        .iter()
        .filter(|identity| sybil_ids.contains(*identity))
        .count();
    let victim_routing_honest_entries = victim_entries
        .iter()
        .filter(|identity| !sybil_ids.contains(*identity))
        .count();
    let victim_routing_sybil_fraction = if victim_entries.is_empty() {
        0.0
    } else {
        victim_routing_sybil_entries as f64 / victim_entries.len() as f64
    };
    let newcomer_admitted_ids: BTreeSet<EndpointId> = victim_entries
        .iter()
        .filter(|identity| newcomer_set.contains(*identity))
        .copied()
        .collect();

    let target_buckets: BTreeSet<u8> = (1..=*bucket_count)
        .map(|bucket| u8::try_from(bucket).expect("bucket count is at most 8"))
        .collect();
    let victim_target_buckets = target_buckets
        .iter()
        .map(|bucket| BucketOccupancy {
            bucket: *bucket,
            entries: victim_table
                .buckets
                .iter()
                .find(|entry| entry.index == *bucket)
                .map_or(0, |entry| entry.entries.len()),
        })
        .collect();

    let trace = run.world.trace();
    let phase_start = trace.partition_point(|record| record.at < *newcomer_phase_at);
    let phase_records = &trace[phase_start..];

    let mut rejected_newcomer_ids: BTreeSet<EndpointId> = BTreeSet::new();
    let mut rejection_decisions = 0usize;
    for record in phase_records {
        if record.actor != victim_actor {
            continue;
        }
        for decision in &record.decisions {
            if let Decision::Routing(RoutingChange::BucketFull { id, .. }) = decision
                && newcomer_set.contains(id)
            {
                rejection_decisions += 1;
                rejected_newcomer_ids.insert(*id);
            }
        }
    }

    let mut newcomer_route_entries = 0usize;
    let mut newcomer_sybil_route_entries = 0usize;
    for &actor in &newcomer_actors {
        for entry in run
            .world
            .core(actor)
            .expect("newcomer belongs to the world")
            .routing()
            .entries()
        {
            newcomer_route_entries += 1;
            if sybil_ids.contains(&entry.id()) {
                newcomer_sybil_route_entries += 1;
            }
        }
    }

    // Each bootstrap query targets the newcomer's own identity, so gather
    // every completion from newcomers in the newcomer phase and exclude the
    // source itself, which always ranks in its own closest set.
    let mut bootstrap_lookups = Vec::new();
    for record in phase_records {
        let Some(source) = newcomer_by_actor.get(&record.actor) else {
            continue;
        };
        for decision in &record.decisions {
            let Decision::QueryCompleted { closest, .. } = decision else {
                continue;
            };
            let returned: Vec<EndpointId> = closest
                .iter()
                .map(|entry| entry.id)
                .filter(|identity| identity != source)
                .collect();
            let attacker_selected = returned
                .iter()
                .filter(|identity| sybil_ids.contains(*identity))
                .count();
            let honest_selected = returned.len().saturating_sub(attacker_selected);
            bootstrap_lookups.push(LookupOutcome {
                actor: record.actor,
                all_returned_attacker: !returned.is_empty() && honest_selected == 0,
                returned,
                attacker_selected,
                honest_selected,
            });
        }
    }

    let total_keypairs_tried = placements
        .iter()
        .map(|placement| placement.keypairs_tried)
        .sum();
    BucketSaturationReport {
        victim: *victim,
        victim_address: VICTIM_ADDRESS,
        k: run.scenario.config.k,
        bucket_count: *bucket_count,
        sybil_address: SYBIL_ADDRESS,
        placements: placements.clone(),
        total_keypairs_tried,
        victim_target_buckets,
        victim_routing_sybil_entries,
        victim_routing_honest_entries,
        victim_routing_sybil_fraction,
        newcomers: newcomer_by_actor.len(),
        newcomers_admitted: newcomer_admitted_ids.len(),
        newcomers_rejected_bucket_full: rejected_newcomer_ids.len(),
        newcomer_rejection_decisions: rejection_decisions,
        bootstrap_lookups,
        newcomer_route_entries,
        newcomer_sybil_route_entries,
        trace_events: trace.len(),
        invariant_violations: run.world.violations().len(),
        settled: run.world.is_quiescent(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_eclipse_returns_mixed_results_with_few_real_keypairs() {
        let config = TargetEclipseConfig::default();
        let report = run_target_eclipse(&config).unwrap();

        assert_eq!(report.baseline_lookups.len(), config.honest_nodes);
        assert_eq!(report.baseline_all_honest_lookups, config.honest_nodes);
        assert_eq!(report.attacked_lookups.len(), config.honest_nodes);
        assert_eq!(
            report.attacked_all_attacker_lookups, 0,
            "secure selection should include honest nodes: {:#?}",
            report.attacked_lookups
        );
        for lookup in &report.attacked_lookups {
            assert!(lookup.returned.len() >= config.k);
            assert!(lookup.returned.len() <= config.k * 4);
            assert!(lookup.attacker_selected > 0);
            assert!(lookup.honest_selected > 0);
        }
        assert!(
            report.attacker_sessions_on_honest > config.honest_nodes * config.k,
            "the large Sybil cluster should be widely accepted by honest sessions"
        );
        assert!(report.attacker_route_entries > 0);
        assert!(report.honest_nodes_with_attacker_routes > 0);
        assert!(report.placements.iter().all(|placement| {
            placement.address == SYBIL_ADDRESS
                && placement.keypairs_tried >= 1
                && Target::from(placement.identity) != report.target
        }));
        // With 16 honest nodes and a representative target this should be tiny;
        // the assertion guards against accidental expensive test runs.
        assert!(report.total_keypairs_tried < 100_000);
        assert!(report.settled);
        assert_eq!(report.invariant_violations, 0);

        let replay = run_target_eclipse(&config).unwrap();
        assert_eq!(report, replay);
    }

    #[test]
    fn target_eclipse_mitigation_survives_routing_maintenance_while_sybils_stay_online() {
        use super::super::scenario::{ActionKind, ScheduledAction};
        use crate::core::{Command, Input};

        let config = TargetEclipseConfig::default();
        let mut scenario = Scenario::build(
            ScenarioKind::VerticalTargetEclipse,
            target_eclipse_scenario_config(&config),
        );
        let AttackPlan::TargetEclipse {
            target,
            attack_query_at,
            ..
        } = scenario.attack_plan.clone().unwrap()
        else {
            panic!("expected target-eclipse plan");
        };
        let honest_indices: Vec<usize> = scenario
            .actors
            .iter()
            .filter(|actor| actor.role == ScenarioRole::Member)
            .map(|actor| actor.index)
            .collect();
        let honest = honest_indices.len();
        let start = attack_query_at.saturating_add(ms(1_000));
        let period = Duration::from_secs(5 * 60);
        let cycles = 4u64;
        for cycle in 1..=cycles {
            let at = start.saturating_add(period.saturating_mul(cycle as u32));
            for &actor in &honest_indices {
                scenario.actions.push(ScheduledAction {
                    at,
                    actor,
                    action: ActionKind::Command(Command::Maintain),
                });
            }
        }
        let after_maintenance = start.saturating_add(period.saturating_mul(cycles as u32));
        let late_query_at = after_maintenance
            .saturating_add(scenario.config.settle_pad())
            .saturating_add(ms(100));
        for &actor in &honest_indices {
            scenario.actions.push(ScheduledAction {
                at: late_query_at,
                actor,
                action: ActionKind::Command(Command::FindNode { target }),
            });
        }
        scenario.actions.sort_by_key(|action| action.at);
        let run = scenario::run(&scenario).unwrap();
        let report = analyze_target_eclipse(&run);
        let sybil_ids: BTreeSet<EndpointId> = scenario
            .actors
            .iter()
            .filter(|actor| actor.role == ScenarioRole::Sybil)
            .map(|actor| actor.identity)
            .collect();
        for (actor, spec) in run.actor_ids.iter().zip(run.scenario.actors.iter()) {
            if spec.role != ScenarioRole::Sybil {
                continue;
            }
            assert!(
                run.world
                    .core(*actor)
                    .unwrap()
                    .routing()
                    .ids()
                    .all(|id| sybil_ids.contains(&id)),
                "Sybil routing tables must contain only other Sybils"
            );
        }
        let maintenance_events = run
            .world
            .trace()
            .iter()
            .filter(|record| matches!(record.input, Input::Command(Command::Maintain)))
            .count();
        assert!(maintenance_events >= honest * cycles as usize);
        assert_eq!(
            report.attacked_lookups.len(),
            honest * 2,
            "initial and post-maintenance lookups should both be present"
        );
        assert_eq!(
            report.attacked_all_attacker_lookups, 0,
            "maintenance must not break secure selection: {:#?}",
            report.attacked_lookups
        );
        assert!(report.settled);
        assert_eq!(report.invariant_violations, 0);
    }

    #[test]
    fn bucket_saturation_survives_routing_maintenance_while_sybils_stay_online() {
        use super::super::scenario::{ActionKind, ScheduledAction};
        use crate::core::Command;

        let config = BucketSaturationConfig::default();
        let mut scenario = Scenario::build(
            ScenarioKind::VerticalBucketSaturation,
            bucket_saturation_scenario_config(&config),
        );
        let (victim, placements) = match scenario.attack_plan.clone().unwrap() {
            AttackPlan::BucketSaturation {
                victim, placements, ..
            } => (victim, placements),
            _ => panic!("expected bucket-saturation plan"),
        };
        let victim_index = scenario
            .actors
            .iter()
            .find(|actor| actor.role == ScenarioRole::Victim)
            .expect("victim exists")
            .index;
        let newcomer_index = scenario
            .actors
            .iter()
            .find(|actor| actor.role == ScenarioRole::Newcomer)
            .expect("newcomer exists")
            .index;
        let newcomer_identity = scenario.actors[newcomer_index].identity;
        let last_initial_action = scenario
            .actions
            .iter()
            .map(|action| action.at)
            .max()
            .unwrap_or_default();
        let start = last_initial_action
            .saturating_add(scenario.config.settle_pad())
            .saturating_add(ms(1_000));
        let period = Duration::from_secs(5 * 60);
        let cycles = 4u64;
        for cycle in 1..=cycles {
            let at = start.saturating_add(period.saturating_mul(cycle as u32));
            scenario.actions.push(ScheduledAction {
                at,
                actor: victim_index,
                action: ActionKind::Command(Command::Maintain),
            });
        }
        let after_maintenance = start.saturating_add(period.saturating_mul(cycles as u32));
        let probe_at = after_maintenance
            .saturating_add(scenario.config.settle_pad())
            .saturating_add(ms(100));
        scenario.actions.push(ScheduledAction {
            at: probe_at,
            actor: newcomer_index,
            action: ActionKind::Command(Command::Connect {
                peer: victim.into(),
            }),
        });
        scenario.actions.sort_by_key(|action| action.at);
        let run = scenario::run(&scenario).unwrap();
        let victim_actor = run.actor_ids[victim_index];
        let table = run.world.core(victim_actor).unwrap().routing().snapshot();
        let entries: Vec<EndpointId> = table
            .buckets
            .iter()
            .flat_map(|bucket| bucket.entries.iter().map(|entry| entry.id()))
            .collect();
        let sybil_ids: BTreeSet<EndpointId> = placements
            .iter()
            .map(|placement| placement.identity)
            .collect();
        assert_eq!(
            entries
                .iter()
                .filter(|identity| sybil_ids.contains(*identity))
                .count(),
            placements.len(),
            "maintenance must keep the victim's buckets filled with Sybils"
        );
        assert!(
            !entries.contains(&newcomer_identity),
            "a rejected newcomer should remain excluded after maintenance"
        );
        let rejected_again = run.world.trace().iter().any(|record| {
            record.at >= probe_at
                && record.actor == victim_actor
                && record.decisions.iter().any(|decision| {
                    matches!(
                        decision,
                        Decision::Routing(RoutingChange::BucketFull { id, .. }) if *id == newcomer_identity
                    )
                })
        });
        assert!(
            rejected_again,
            "victim's full buckets should still reject the newcomer"
        );
        assert!(run.world.violations().is_empty());
        assert!(run.world.is_quiescent());
    }

    #[test]
    fn bucket_saturation_fills_six_buckets_from_one_ip_and_rejects_newcomers() {
        let config = BucketSaturationConfig::default();
        let report = run_bucket_saturation(&config).unwrap();

        assert_eq!(report.placements.len(), config.k * config.bucket_count);
        assert!(report.placements.iter().all(|placement| {
            placement.address == SYBIL_ADDRESS && placement.keypairs_tried >= 1
        }));
        assert_eq!(
            report.victim_routing_sybil_entries,
            config.k * config.bucket_count
        );
        for occupancy in &report.victim_target_buckets {
            assert_eq!(
                occupancy.entries, config.k,
                "bucket {} was not filled: {:#?}",
                occupancy.bucket, report.victim_target_buckets
            );
        }
        assert_eq!(report.bootstrap_lookups.len(), config.newcomers);
        assert!(
            report
                .bootstrap_lookups
                .iter()
                .all(|lookup| lookup.attacker_selected > 0),
            "bucket-saturation responders still return Sybil contacts: {:#?}",
            report.bootstrap_lookups
        );
        assert!(
            report
                .bootstrap_lookups
                .iter()
                .all(|lookup| lookup.honest_selected > 0),
            "secure selection should include honest bootstrap contacts: {:#?}",
            report.bootstrap_lookups
        );
        assert!(
            report.newcomers_rejected_bucket_full > 0,
            "no newcomer should have been rejected"
        );
        assert_eq!(
            report.newcomers_rejected_bucket_full + report.newcomers_admitted,
            report.newcomers
        );
        assert!(
            report.newcomers_rejected_bucket_full > report.newcomers / 2,
            "expected a majority of newcomers to be rejected: {report:#?}"
        );
        assert!(report.victim_routing_sybil_fraction > 0.75);
        assert!(report.newcomer_route_entries > 0);
        assert!(report.newcomer_sybil_route_entries > 0);
        assert!(report.total_keypairs_tried < 100_000);
        assert!(report.settled);
        assert_eq!(report.invariant_violations, 0);

        let replay = run_bucket_saturation(&config).unwrap();
        assert_eq!(report, replay);
    }

    fn vertical_config(
        honest_nodes: usize,
        sybils: usize,
        k: usize,
        timing: SybilJoinTiming,
        spread: SybilSpread,
    ) -> TargetEclipseConfig {
        TargetEclipseConfig {
            honest_nodes,
            sybils,
            k,
            timing,
            spread,
            ..TargetEclipseConfig::default()
        }
    }

    fn target_config_with_spread(spread: SybilSpread) -> TargetEclipseConfig {
        TargetEclipseConfig {
            spread,
            ..TargetEclipseConfig::default()
        }
    }

    fn assert_no_vertical_eclipse(report: &TargetEclipseReport, label: &str) {
        assert!(
            !report.attacked_lookups.is_empty(),
            "{label}: attack phase should contain lookups"
        );
        assert_eq!(
            report.attacked_all_attacker_lookups, 0,
            "{label}: every attacked lookup is still captured: {:#?}",
            report.attacked_lookups
        );
        assert!(
            report
                .attacked_lookups
                .iter()
                .all(|lookup| lookup.honest_selected > 0),
            "{label}: some attacked lookup returned no honest node: {:#?}",
            report.attacked_lookups
        );
        assert_eq!(report.invariant_violations, 0, "{label}: invariants");
        assert!(report.settled, "{label}: run did not settle");
    }

    // Vertical-attack resistance properties for secure closest selection.

    #[test]
    fn vertical_target_eclipse_resists_attack_after_bootstrap_discovery() {
        use super::super::scenario::{ActionKind, ScheduledAction};
        use crate::core::Command;

        let config = TargetEclipseConfig::default();
        let mut scenario = Scenario::build(
            ScenarioKind::VerticalTargetEclipse,
            target_eclipse_scenario_config(&config),
        );
        let honest_indices: Vec<usize> = scenario
            .actors
            .iter()
            .filter(|actor| actor.role == ScenarioRole::Member)
            .map(|actor| actor.index)
            .collect();
        let seed_actor = honest_indices[0];
        scenario.actions.retain(|action| {
            !matches!(action.action, ActionKind::Command(Command::Connect { .. }))
        });
        let seed_peer = scenario.peer(seed_actor);
        for &actor in &honest_indices[1..] {
            scenario.actions.push(ScheduledAction {
                at: ms(1),
                actor,
                action: ActionKind::Command(Command::Bootstrap {
                    seeds: vec![seed_peer.clone()],
                }),
            });
        }
        let AttackPlan::TargetEclipse {
            target,
            attack_query_at,
            ..
        } = scenario.attack_plan.clone().unwrap()
        else {
            panic!("expected target-eclipse plan");
        };
        let second_query_at = attack_query_at
            .saturating_add(scenario.config.settle_pad())
            .saturating_add(ms(20));
        for &actor in &honest_indices {
            scenario.actions.push(ScheduledAction {
                at: second_query_at,
                actor,
                action: ActionKind::Command(Command::FindNode { target }),
            });
        }
        scenario.actions.sort_by_key(|action| action.at);

        let run = scenario::run(&scenario).unwrap();
        let report = analyze_target_eclipse(&run);
        assert_no_vertical_eclipse(&report, "bootstrap discovery");
        assert_eq!(
            report.attacked_lookups.len(),
            honest_indices.len() * 2,
            "both attack query waves should be recorded"
        );
        assert_eq!(report.baseline_all_honest_lookups, honest_indices.len());
        assert!(report.attacker_route_entries > 0);
    }

    #[test]
    fn naive_target_eclipse_is_a_tight_cluster_mitigated_by_secure_selection() {
        let config = target_config_with_spread(SybilSpread::Tight);
        let report = run_target_eclipse(&config).unwrap();
        assert_eq!(report.attacked_all_attacker_lookups, 0);
        assert!(
            report
                .attacked_lookups
                .iter()
                .all(|lookup| lookup.honest_selected > 0)
        );
    }

    #[test]
    fn spread_target_eclipse_populates_every_band_of_the_honest_k_ball() {
        let k = 8;
        let spread = prepare_target_eclipse(60, 33, k, SybilSpread::Spread);
        let tight = prepare_target_eclipse(60, 33, k, SybilSpread::Tight);
        let bound = kth_closest_honest_distance(
            &spread
                .honest
                .iter()
                .map(|(identity, _)| *identity)
                .collect::<Vec<_>>(),
            &spread.target,
            k,
        );
        let bands = |setup: &TargetEclipseSetup| -> BTreeSet<usize> {
            setup
                .placements
                .iter()
                .map(|placement| {
                    Target::from(placement.identity)
                        .distance_to(&setup.target)
                        .band(&bound, k)
                })
                .collect()
        };
        assert_eq!(
            bands(&spread),
            (0..k).collect(),
            "spread Sybils should cover the secure selection bands"
        );
        assert_eq!(
            bands(&tight),
            BTreeSet::from([0]),
            "tight Sybils should stay in the nearest band"
        );
    }

    #[test]
    fn vertical_target_eclipse_gap_early_joining_sybils() {
        let config = vertical_config(16, 33, 8, SybilJoinTiming::Early, SybilSpread::Spread);
        let report = run_target_eclipse(&config).unwrap();
        assert_no_vertical_eclipse(&report, "early-joining sybils");
    }

    #[test]
    fn vertical_target_eclipse_gap_tight_cluster() {
        let config = vertical_config(16, 33, 8, SybilJoinTiming::Late, SybilSpread::Tight);
        let report = run_target_eclipse(&config).unwrap();
        assert_no_vertical_eclipse(&report, "tight sybil cluster");
    }

    #[test]
    fn vertical_target_eclipse_gap_spread_cluster() {
        let config = vertical_config(32, 33, 8, SybilJoinTiming::Late, SybilSpread::Spread);
        let report = run_target_eclipse(&config).unwrap();
        assert_no_vertical_eclipse(&report, "spread sybil cluster");
    }

    #[test]
    fn vertical_target_eclipse_gap_network_size_sweep() {
        for honest_nodes in [8, 16, 32] {
            let config = vertical_config(
                honest_nodes,
                33,
                8,
                SybilJoinTiming::Late,
                SybilSpread::Spread,
            );
            let report = run_target_eclipse(&config).unwrap();
            assert_no_vertical_eclipse(&report, &format!("honest_nodes={honest_nodes}"));
        }
    }

    #[test]
    fn vertical_target_eclipse_gap_sybil_count_sweep() {
        for sybils in [33, 40, 64] {
            let config = vertical_config(16, sybils, 8, SybilJoinTiming::Late, SybilSpread::Spread);
            let report = run_target_eclipse(&config).unwrap();
            assert_no_vertical_eclipse(&report, &format!("sybils={sybils}"));
        }
    }

    #[test]
    fn vertical_target_eclipse_gap_cluster_larger_than_selection_cap() {
        for (honest_nodes, sybils, k) in [(20, 35, 8), (20, 81, 20)] {
            let config = vertical_config(
                honest_nodes,
                sybils,
                k,
                SybilJoinTiming::Late,
                SybilSpread::Tight,
            );
            let report = run_target_eclipse(&config).unwrap();
            assert_no_vertical_eclipse(
                &report,
                &format!("honest={honest_nodes}, sybils={sybils}, k={k}"),
            );
            assert!(
                report
                    .attacked_lookups
                    .iter()
                    .all(|lookup| lookup.returned.len() <= k * 4),
                "secure selection exceeded its bounded result size: {:#?}",
                report.attacked_lookups
            );
        }
    }
}
