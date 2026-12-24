//! Baseline Sybil attacks against the current, unhardened routing table.
//!
//! These simulations intentionally use only ordinary protocol behavior. The
//! attacker generates real Ed25519 identities, connects, and answers requests
//! like any other node. The only advantages modeled are:
//!
//! - endpoint identities can be generated until their ring distance is useful;
//! - inbound confirmed sessions are admitted without address diversity limits;
//! - routing and lookup results rank only by ring distance.
//!
//! Both attacks use a single shared IPv4 address for every Sybil. That makes
//! the absence of open-plane address limits explicit rather than accidental.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use super::sim::{ActorId, World, WorldConfig, identity_from_seed};
use crate::core::{Command, Decision};
use crate::{Distance, RoutingChange, Target};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(100);
const KEYPAIR_LIMIT: u64 = 1 << 24;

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

fn world_config(
    latency: Duration,
    request_timeout: Duration,
    k: usize,
    alpha: usize,
) -> WorldConfig {
    let mut config = WorldConfig::new(latency);
    config.k = k;
    config.alpha = alpha;
    config.request_timeout = request_timeout;
    config
}

fn run_world(world: &mut World) {
    while world.step().is_some() {}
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

fn collect_lookups(
    world: &World,
    honest_actors: &[ActorId],
    attacker_identities: &BTreeSet<EndpointId>,
    target: Target,
) -> Vec<LookupOutcome> {
    let honest: BTreeSet<ActorId> = honest_actors.iter().copied().collect();
    let mut outcomes = Vec::new();
    for record in world.trace() {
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
            if *completed_target != target {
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

fn schedule_honest_mesh(
    world: &mut World,
    honest_actors: &[ActorId],
    honest_identities: &[EndpointId],
    at: Duration,
) {
    for (left, &left_actor) in honest_actors.iter().enumerate() {
        for right_identity in honest_identities.iter().skip(left + 1) {
            world
                .command(
                    left_actor,
                    at,
                    Command::Connect {
                        peer: (*right_identity).into(),
                    },
                )
                .expect("honest actors exist");
        }
    }
}

fn schedule_lookups(world: &mut World, honest_actors: &[ActorId], target: Target, at: Duration) {
    for &actor in honest_actors {
        world
            .command(actor, at, Command::FindNode { target })
            .expect("honest actors exist");
    }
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
}

impl Default for TargetEclipseConfig {
    fn default() -> Self {
        Self {
            honest_nodes: 16,
            sybils: 8,
            k: 8,
            alpha: 3,
            latency: ms(5),
            request_timeout: ms(100),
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
            self.honest_nodes <= 253 && self.sybils <= 253,
            "simulation address helpers support at most 253 nodes per kind"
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

/// Run an honest-only baseline and the same network after targeted Sybils join.
///
/// Every Sybil is ground until its ring distance to the target is smaller than
/// that of every honest node. With `sybils == k`, the expected final closest
/// set is therefore entirely attacker-controlled.
pub fn run_target_eclipse(
    config: &TargetEclipseConfig,
) -> Result<TargetEclipseReport, super::sim::WorldError> {
    config.validate();
    let honest_identities: Vec<EndpointId> =
        (0..config.honest_nodes).map(honest_identity).collect();
    let (target, closest_honest, closest_honest_leading_zeros) =
        choose_eclipse_target(&honest_identities);
    let placements: Vec<SybilPlacement> = (0..config.sybils)
        .map(|slot| grind_closer_than(&target, &closest_honest, slot))
        .collect();
    let total_keypairs_tried = placements
        .iter()
        .map(|placement| placement.keypairs_tried)
        .sum();
    let sybil_ids: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();
    assert_eq!(
        sybil_ids.len(),
        config.sybils,
        "grinding produced duplicate identities"
    );

    // Baseline: the same honest network and target, with no Sybils present.
    let mut baseline_world = World::with_config(world_config(
        config.latency,
        config.request_timeout,
        config.k,
        config.alpha,
    ));
    baseline_world.enable_invariant_checks();
    let mut baseline_actors = Vec::with_capacity(config.honest_nodes);
    for (index, &identity) in honest_identities.iter().enumerate() {
        baseline_actors.push(baseline_world.add_node(
            identity,
            honest_address(index),
            CONNECT_TIMEOUT,
        ));
    }
    schedule_honest_mesh(
        &mut baseline_world,
        &baseline_actors,
        &honest_identities,
        ms(1),
    );
    run_world(&mut baseline_world);
    let baseline_query_at = baseline_world.now().saturating_add(ms(1));
    schedule_lookups(
        &mut baseline_world,
        &baseline_actors,
        target,
        baseline_query_at,
    );
    run_world(&mut baseline_world);
    let baseline_lookups =
        collect_lookups(&baseline_world, &baseline_actors, &BTreeSet::new(), target);
    let baseline_all_honest_lookups = baseline_lookups
        .iter()
        .filter(|lookup| lookup.honest_selected == lookup.returned.len())
        .count();
    assert_eq!(baseline_lookups.len(), config.honest_nodes);
    assert_eq!(baseline_all_honest_lookups, config.honest_nodes);
    assert!(
        baseline_world.violations().is_empty(),
        "baseline invariant violations: {:#?}",
        baseline_world.violations()
    );

    // Attack: the same honest network, then Sybils join and connect normally.
    let mut world = World::with_config(world_config(
        config.latency,
        config.request_timeout,
        config.k,
        config.alpha,
    ));
    world.enable_invariant_checks();
    let mut honest_actors = Vec::with_capacity(config.honest_nodes);
    for (index, &identity) in honest_identities.iter().enumerate() {
        honest_actors.push(world.add_node(identity, honest_address(index), CONNECT_TIMEOUT));
    }
    let mut sybil_actors = Vec::with_capacity(config.sybils);
    for placement in &placements {
        sybil_actors.push(world.add_node_offline(
            placement.identity,
            placement.address,
            CONNECT_TIMEOUT,
        ));
    }
    schedule_honest_mesh(&mut world, &honest_actors, &honest_identities, ms(1));
    run_world(&mut world);

    let join_at = world.now().saturating_add(ms(1));
    for &actor in &sybil_actors {
        world.set_online(actor, join_at, true)?;
    }
    // Each Sybil joins the network through one honest seed. Its bootstrap
    // lookup targets its own identity, walking toward the target area and
    // giving ordinary nodes there a chance to learn it.
    for (sybil_index, &sybil_actor) in sybil_actors.iter().enumerate() {
        let join_command_at = join_at.saturating_add(ms(1 + sybil_index as u64));
        world.command(
            sybil_actor,
            join_command_at,
            Command::Bootstrap {
                seeds: vec![honest_identities[0].into()],
            },
        )?;
    }
    run_world(&mut world);
    let attack_query_at = world.now().saturating_add(ms(1));
    schedule_lookups(&mut world, &honest_actors, target, attack_query_at);
    run_world(&mut world);

    let attacked_lookups = collect_lookups(&world, &honest_actors, &sybil_ids, target);
    assert_eq!(attacked_lookups.len(), config.honest_nodes);
    let attacked_all_attacker_lookups = attacked_lookups
        .iter()
        .filter(|lookup| lookup.all_returned_attacker)
        .count();

    let mut attacker_sessions_on_honest = 0usize;
    let mut attacker_route_entries = 0usize;
    let mut honest_route_entries = 0usize;
    let mut honest_nodes_with_attacker_routes = 0usize;
    for &actor in &honest_actors {
        let snapshot = world.core(actor)?.snapshot();
        let sessions_to_attackers = snapshot
            .sessions
            .iter()
            .filter(|session| sybil_ids.contains(&session.peer.id))
            .count();
        attacker_sessions_on_honest += sessions_to_attackers;
        let table = snapshot
            .routing
            .buckets
            .iter()
            .flat_map(|bucket| bucket.entries.iter());
        let mut node_attackers = 0usize;
        for entry in table {
            if sybil_ids.contains(&entry.id()) {
                attacker_route_entries += 1;
                node_attackers += 1;
            } else {
                honest_route_entries += 1;
            }
        }
        if node_attackers > 0 {
            honest_nodes_with_attacker_routes += 1;
        }
    }

    let settled = world.is_quiescent();
    let report = TargetEclipseReport {
        honest_nodes: config.honest_nodes,
        sybils: config.sybils,
        k: config.k,
        alpha: config.alpha,
        target,
        sybil_address: SYBIL_ADDRESS,
        closest_honest_leading_zeros,
        placements,
        total_keypairs_tried,
        baseline_lookups,
        attacked_lookups,
        baseline_all_honest_lookups,
        attacked_all_attacker_lookups,
        attacker_sessions_on_honest,
        attacker_route_entries,
        honest_route_entries,
        honest_nodes_with_attacker_routes,
        trace_events: world.trace().len(),
        invariant_violations: world.violations().len(),
        settled,
    };
    Ok(report)
}

/// Configuration for same-address bucket flooding of one victim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BucketFloodConfig {
    pub k: usize,
    /// Fill buckets `1..=bucket_count` relative to the victim.
    pub bucket_count: usize,
    pub newcomers: usize,
    pub alpha: usize,
    pub latency: Duration,
    pub request_timeout: Duration,
}

impl Default for BucketFloodConfig {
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

impl BucketFloodConfig {
    fn validate(&self) {
        assert!(self.k > 0, "K must be positive");
        assert!(self.bucket_count > 0, "bucket count must be positive");
        assert!(
            self.bucket_count <= 8,
            "bucket flooding is limited to buckets 1..=8"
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
pub struct BucketFloodReport {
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
    /// Bootstrap queries run by the newcomers against the flooded victim.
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

/// Flood one victim's routing buckets from a single shared address, then let
/// honest newcomers bootstrap from it.
///
/// Sybils only connect to the victim. They receive no trust and forge no
/// messages; the current table admits them solely because each session is
/// confirmed and its bucket has space.
pub fn run_bucket_flood(
    config: &BucketFloodConfig,
) -> Result<BucketFloodReport, super::sim::WorldError> {
    config.validate();
    let victim = victim_identity();
    let mut placements = Vec::with_capacity(config.k * config.bucket_count);
    for bucket_value in 1..=config.bucket_count {
        let bucket = u8::try_from(bucket_value).expect("bucket count is at most 8");
        for slot in 0..config.k {
            placements.push(grind_into_bucket(&victim, bucket, slot));
        }
    }
    let total_keypairs_tried = placements
        .iter()
        .map(|placement| placement.keypairs_tried)
        .sum();
    let sybil_ids: BTreeSet<EndpointId> = placements
        .iter()
        .map(|placement| placement.identity)
        .collect();
    assert_eq!(
        sybil_ids.len(),
        placements.len(),
        "bucket grinding produced duplicate identities"
    );

    let newcomer_identities: Vec<EndpointId> =
        (0..config.newcomers).map(newcomer_identity).collect();
    assert!(
        newcomer_identities
            .iter()
            .all(|identity| !sybil_ids.contains(identity) && *identity != victim),
        "generated identities collided"
    );

    let mut world = World::with_config(world_config(
        config.latency,
        config.request_timeout,
        config.k,
        config.alpha,
    ));
    world.enable_invariant_checks();
    let victim_actor = world.add_node(victim, VICTIM_ADDRESS, CONNECT_TIMEOUT);
    let mut sybil_actors = Vec::with_capacity(placements.len());
    for placement in &placements {
        sybil_actors.push(world.add_node_offline(
            placement.identity,
            placement.address,
            CONNECT_TIMEOUT,
        ));
    }
    let mut newcomer_actors = Vec::with_capacity(config.newcomers);
    for (index, &identity) in newcomer_identities.iter().enumerate() {
        newcomer_actors.push(world.add_node_offline(
            identity,
            newcomer_address(index),
            CONNECT_TIMEOUT,
        ));
    }

    let join_at = ms(1);
    for &actor in &sybil_actors {
        world.set_online(actor, join_at, true)?;
    }
    // One outbound connect per Sybil. The victim only sees confirmed inbound
    // sessions; there is no address diversity check in the current table.
    for (index, &actor) in sybil_actors.iter().enumerate() {
        world.command(
            actor,
            join_at.saturating_add(ms(1 + index as u64)),
            Command::Connect {
                peer: victim.into(),
            },
        )?;
    }
    run_world(&mut world);

    // An honest newcomer arrives after the buckets are already full and tries
    // to join through the victim.
    let newcomer_join_at = world.now().saturating_add(ms(1));
    for &actor in &newcomer_actors {
        world.set_online(actor, newcomer_join_at, true)?;
    }
    let newcomer_phase_start = world.trace().len();
    for (index, &actor) in newcomer_actors.iter().enumerate() {
        world.command(
            actor,
            newcomer_join_at.saturating_add(ms(1 + index as u64)),
            Command::Bootstrap {
                seeds: vec![victim.into()],
            },
        )?;
    }
    run_world(&mut world);

    let victim_table = world.core(victim_actor)?.routing().snapshot();
    let victim_entries: BTreeSet<EndpointId> = victim_table
        .buckets
        .iter()
        .flat_map(|bucket| bucket.entries.iter().map(|entry| entry.id()))
        .collect();

    let victim_routing_sybil_entries = victim_entries
        .iter()
        .filter(|identity| sybil_ids.contains(*identity))
        .count();
    let newcomer_set: BTreeSet<EndpointId> = newcomer_identities.iter().copied().collect();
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

    let target_buckets: BTreeSet<u8> = (1..=config.bucket_count)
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

    let mut rejected_newcomer_ids: BTreeSet<EndpointId> = BTreeSet::new();
    let mut rejection_decisions = 0usize;
    for record in &world.trace()[newcomer_phase_start..] {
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
    let newcomers_rejected_bucket_full = rejected_newcomer_ids.len();

    let mut newcomer_route_entries = 0usize;
    let mut newcomer_sybil_route_entries = 0usize;
    for &actor in &newcomer_actors {
        for entry in world.core(actor)?.routing().entries() {
            newcomer_route_entries += 1;
            if sybil_ids.contains(&entry.id()) {
                newcomer_sybil_route_entries += 1;
            }
        }
    }

    // Each bootstrap query targets the newcomer's own identity, so gather
    // every completion from newcomers in the newcomer phase.
    let newcomer_by_actor: BTreeMap<ActorId, EndpointId> = newcomer_actors
        .iter()
        .copied()
        .zip(newcomer_identities.iter().copied())
        .collect();
    let mut bootstrap_lookups = Vec::new();
    for record in &world.trace()[newcomer_phase_start..] {
        let Some(source) = newcomer_by_actor.get(&record.actor) else {
            continue;
        };
        for decision in &record.decisions {
            let Decision::QueryCompleted { closest, .. } = decision else {
                continue;
            };
            // Bootstrap targets the newcomer itself, so the query source always
            // ranks in the closest set. Count only contacts returned by peers.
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

    let report = BucketFloodReport {
        victim,
        victim_address: VICTIM_ADDRESS,
        k: config.k,
        bucket_count: config.bucket_count,
        sybil_address: SYBIL_ADDRESS,
        placements,
        total_keypairs_tried,
        victim_target_buckets,
        victim_routing_sybil_entries,
        victim_routing_honest_entries,
        victim_routing_sybil_fraction,
        newcomers: config.newcomers,
        newcomers_admitted: newcomer_admitted_ids.len(),
        newcomers_rejected_bucket_full,
        newcomer_rejection_decisions: rejection_decisions,
        bootstrap_lookups,
        newcomer_route_entries,
        newcomer_sybil_route_entries,
        trace_events: world.trace().len(),
        invariant_violations: world.violations().len(),
        settled: world.is_quiescent(),
    };
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_eclipse_uses_few_real_keypairs_and_captures_every_lookup() {
        let config = TargetEclipseConfig::default();
        let report = run_target_eclipse(&config).unwrap();

        assert_eq!(report.baseline_lookups.len(), config.honest_nodes);
        assert_eq!(report.baseline_all_honest_lookups, config.honest_nodes);
        assert_eq!(report.attacked_lookups.len(), config.honest_nodes);
        assert_eq!(
            report.attacked_all_attacker_lookups, config.honest_nodes,
            "every honest lookup should return only Sybils: {:#?}",
            report.attacked_lookups
        );
        for lookup in &report.attacked_lookups {
            assert_eq!(lookup.returned.len(), config.k);
            assert_eq!(lookup.attacker_selected, config.k);
            assert_eq!(lookup.honest_selected, 0);
        }
        assert_eq!(
            report.attacker_sessions_on_honest,
            config.honest_nodes * config.sybils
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
    fn bucket_flood_fills_six_buckets_from_one_ip_and_rejects_newcomers() {
        let config = BucketFloodConfig::default();
        let report = run_bucket_flood(&config).unwrap();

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

        let replay = run_bucket_flood(&config).unwrap();
        assert_eq!(report, replay);
    }
}
