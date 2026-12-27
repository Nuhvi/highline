//! Run the baseline Sybil attacks against the unhardened routing table.
//!
//! ```sh
//! cargo run --example sybil_attack --features harness
//! cargo run --example sybil_attack --features harness -- --json
//! ```

use std::error::Error;

use highline::harness::attack::{
    BucketSaturationConfig, BucketSaturationReport, TargetEclipseConfig, TargetEclipseReport,
    run_bucket_saturation, run_target_eclipse,
};

fn print_eclipse(report: &TargetEclipseReport) {
    let baseline_returned: usize = report
        .baseline_lookups
        .iter()
        .map(|lookup| lookup.returned.len())
        .sum();
    let baseline_honest: usize = report
        .baseline_lookups
        .iter()
        .map(|lookup| lookup.honest_selected)
        .sum();
    let attacked_returned: usize = report
        .attacked_lookups
        .iter()
        .map(|lookup| lookup.returned.len())
        .sum();
    let attacked_by_sybils: usize = report
        .attacked_lookups
        .iter()
        .map(|lookup| lookup.attacker_selected)
        .sum();
    let routes_total = report.attacker_route_entries + report.honest_route_entries;

    println!("Vertical target eclipse (ID clustering / grinding)");
    println!(
        "  honest nodes: {}, Sybils: {} (all from {}), K: {}, alpha: {}",
        report.honest_nodes, report.sybils, report.sybil_address, report.k, report.alpha
    );
    println!(
        "  target: {} (closest honest distance has {} leading zero bits)",
        report.target, report.closest_honest_leading_zeros
    );
    println!(
        "  keypairs generated: {} total ({}..{} per Sybil)",
        report.total_keypairs_tried,
        report
            .placements
            .iter()
            .map(|placement| placement.keypairs_tried)
            .min()
            .unwrap_or(0),
        report
            .placements
            .iter()
            .map(|placement| placement.keypairs_tried)
            .max()
            .unwrap_or(0)
    );
    println!(
        "  baseline: {}/{} lookups returned only honest nodes; {}/{} results honest",
        report.baseline_all_honest_lookups,
        report.baseline_lookups.len(),
        baseline_honest,
        baseline_returned
    );
    println!(
        "  attacked: {}/{} lookups returned only Sybils; {}/{} results Sybils",
        report.attacked_all_attacker_lookups,
        report.attacked_lookups.len(),
        attacked_by_sybils,
        attacked_returned
    );
    println!(
        "  accepted Sybil sessions on honest nodes: {}",
        report.attacker_sessions_on_honest
    );
    println!(
        "  honest routing tables: {} Sybil / {} total entries ({:.1}%), present on {}/{} nodes",
        report.attacker_route_entries,
        routes_total,
        100.0 * report.attacker_route_entries as f64 / routes_total.max(1) as f64,
        report.honest_nodes_with_attacker_routes,
        report.honest_nodes
    );
    println!(
        "  events: {}, settled: {}, invariant violations: {}",
        report.trace_events, report.settled, report.invariant_violations
    );
}

fn print_bucket_saturation(report: &BucketSaturationReport) {
    let bootstrap_returned: usize = report
        .bootstrap_lookups
        .iter()
        .map(|lookup| lookup.returned.len())
        .sum();
    let bootstrap_sybils: usize = report
        .bootstrap_lookups
        .iter()
        .map(|lookup| lookup.attacker_selected)
        .sum();

    println!();
    println!("Vertical bucket saturation (single-address inbound Sybils)");
    println!(
        "  victim: {}; Sybils: {} from {}, K: {}; targeted buckets: 1..={}",
        report.victim,
        report.placements.len(),
        report.sybil_address,
        report.k,
        report.bucket_count
    );
    println!(
        "  keypairs generated: {} total ({}..{} per Sybil)",
        report.total_keypairs_tried,
        report
            .placements
            .iter()
            .map(|placement| placement.keypairs_tried)
            .min()
            .unwrap_or(0),
        report
            .placements
            .iter()
            .map(|placement| placement.keypairs_tried)
            .max()
            .unwrap_or(0)
    );
    let filled = report
        .victim_target_buckets
        .iter()
        .filter(|bucket| bucket.entries == report.k)
        .count();
    println!(
        "  victim buckets filled: {}/{}; Sybil routing share: {}/{} ({:.1}%)",
        filled,
        report.bucket_count,
        report.victim_routing_sybil_entries,
        report.victim_routing_sybil_entries + report.victim_routing_honest_entries,
        100.0 * report.victim_routing_sybil_fraction
    );
    println!(
        "  newcomers rejected because buckets were full: {}/{} ({} recorded rejection decisions)",
        report.newcomers_rejected_bucket_full,
        report.newcomers,
        report.newcomer_rejection_decisions
    );
    println!(
        "  newcomers admitted to victim table: {}",
        report.newcomers_admitted
    );
    println!(
        "  newcomer bootstrap results that were Sybils: {}/{} ({:.1}%)",
        bootstrap_sybils,
        bootstrap_returned,
        100.0 * bootstrap_sybils as f64 / bootstrap_returned.max(1) as f64
    );
    println!(
        "  newcomer routing tables: {} Sybil / {} total entries ({:.1}%)",
        report.newcomer_sybil_route_entries,
        report.newcomer_route_entries,
        100.0 * report.newcomer_sybil_route_entries as f64
            / report.newcomer_route_entries.max(1) as f64
    );
    println!(
        "  events: {}, settled: {}, invariant violations: {}",
        report.trace_events, report.settled, report.invariant_violations
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    let eclipse = run_target_eclipse(&TargetEclipseConfig::default())?;
    let saturation = run_bucket_saturation(&BucketSaturationConfig::default())?;
    if std::env::args().any(|argument| argument == "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&(&eclipse, &saturation))?
        );
    } else {
        print_eclipse(&eclipse);
        print_bucket_saturation(&saturation);
    }
    Ok(())
}
