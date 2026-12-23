# Highline

Spiritual successor to Mainline DHT: a server-capable, QUIC/0-RTT DHT with a
public routing table and a permissioned (WoT) routing table.

![Highline routing simulation](assets/highline-simulation.png)

## Simulation harness

The deterministic world in `src/sim.rs` supports scheduled actor actions,
offline/rejoin churn, seeded jitter and delivery order, asymmetric reply delay,
deterministic packet loss and duplication, and invariant checks. Worlds can be
checkpointed to serializable state (including pending deliveries and RNG state)
and resumed with the same future trace. Lookups are driven by the same pure
policy in `src/lookup.rs` for both cores and web previews.

Declarative scenarios live in `src/scenario.rs`: bootstrap from seeds, joining
a warmed DHT through non-seed members, majority churn and rejoin through
remembered contacts, and arbitrary-target lookup sweeps. `sweep_convergence`
runs a scenario across schedule seeds and reports recall, worst-run recall, and
top-candidate accuracy. Run the scenario tests with:

```sh
cargo test --lib scenario::tests
```

The web simulator exposes the same scenarios, jitter, reply delay, loss,
duplication, schedule seed, and sweep-seed controls, and reports lookup
convergence in its status line:

```sh
cargo run --example web_sim
```
