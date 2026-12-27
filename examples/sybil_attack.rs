//! Run the baseline Sybil attack against the unhardened routing table.
//!
//! ```sh
//! cargo run --example sybil_attack --features harness
//! cargo run --example sybil_attack --features harness -- --json
//! ```

use std::error::Error;

use highline::harness::attack::{TargetEclipseConfig, TargetEclipseReport, run_target_eclipse};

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

fn main() -> Result<(), Box<dyn Error>> {
    let eclipse = run_target_eclipse(&TargetEclipseConfig::default())?;
    if std::env::args().any(|argument| argument == "--json") {
        println!("{}", serde_json::to_string_pretty(&eclipse)?);
    } else {
        print_eclipse(&eclipse);
    }
    Ok(())
}
