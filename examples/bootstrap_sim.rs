//! Simulate nodes joining through a small, fixed set of bootstrap seeds.
//!
//! Each new node searches toward its own endpoint ID. The simulation ends when
//! no more events are pending; the report below checks that every node has
//! learned every other node through confirmed sessions.

use std::error::Error;
use std::net::{IpAddr, Ipv4Addr};

use highline::core::Command;
use highline::sim::{World, identity_from_seed};

const NODE_COUNT: u8 = 12;
const SEED_COUNT: usize = 2;

fn main() -> Result<(), Box<dyn Error>> {
    let mut world = World::new(5);
    let mut actors = Vec::new();

    for index in 0..NODE_COUNT {
        let actor = world.add_node(
            identity_from_seed([index + 1; 32]),
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, index + 1)),
            100,
        );

        if !actors.is_empty() {
            let seeds = actors
                .iter()
                .take(SEED_COUNT)
                .map(|&seed| world.peer(seed).unwrap().clone())
                .collect();
            world.command(actor, world.now(), Command::Bootstrap { seeds })?;
        }

        while world.step().is_some() {}
        actors.push(actor);
    }

    let expected = actors.len() - 1;
    let mut all_converged = true;
    for &actor in &actors {
        let routing = world.core(actor)?.routing();
        println!(
            "node {:>2}: {:>2}/{expected} routed peers, {} buckets occupied",
            actor.get(),
            routing.len(),
            routing.snapshot().buckets.len()
        );
        all_converged &= routing.len() == expected;
    }

    println!();
    println!(
        "trace records: {}, virtual time: {}, pending events: {}",
        world.trace().len(),
        world.now(),
        world.snapshot().pending_events
    );
    println!("routing tables converged through {SEED_COUNT} bootstrap seeds: {all_converged}");

    if !all_converged {
        return Err("routing tables did not converge".into());
    }
    Ok(())
}
