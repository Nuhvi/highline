//! Run a small deterministic simulation and print its trace and final state.
//!
//! The JSON lines are an execution trace: each record has a stable id, an
//! optional cause pointing at the record whose effect scheduled this event,
//! the input that was processed, the emitted effects, and semantic decisions.
//! A visualization can replay this trace and pair it with the final snapshot.

use std::net::{IpAddr, Ipv4Addr};

use highline::core::Command;
use highline::sim::{World, identity_from_seed};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut world = World::new(10);
    let alice = world.add_node(
        identity_from_seed([0x01; 32]),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
        30,
    );
    let bob = world.add_node(
        identity_from_seed([0x02; 32]),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)),
        30,
    );

    let bob_peer = world.peer(bob)?.clone();
    world.command(alice, 0, Command::Connect { peer: bob_peer })?;

    while let Some(record) = world.step() {
        println!("{}", serde_json::to_string(&record)?);
    }

    println!();
    println!("{}", serde_json::to_string_pretty(&world.snapshot())?);
    Ok(())
}
