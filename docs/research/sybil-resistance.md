# Sybil resistance scratchpad

Working notes on target-eclipse / vertical Sybil resistance for highline.

## Current code behavior

- `RoutingTable::insert` (`src/core/routing.rs`):
  - Existing node: refreshes `last_seen`, moves to MRU end.
  - Non-full bucket: appends the newcomer; never evicts an existing entry.
  - Full bucket: returns `BucketFull`; core queues at most one pending
    replacement candidate per bucket and probes the least-recently-seen entry.
    The victim is replaced only after the probe/dial fails. A responsive victim
    keeps its slot and the pending candidate is discarded.
  - `RoutingTable::insert_with_stale` remains available for explicit age-based
    tests/policies, but the protocol core no longer uses it.
- `ping_and_purge` (`src/core/mod.rs`):
  - Probes every routed entry older than `ping_backoff`; stale entries are no
    longer purged by age before probing.
  - A responsive probe or any authenticated interaction refreshes the entry and
    discards pending replacement state.
  - An unresponsive entry is removed only through failure handling/pending
    replacement after a failed probe/dial. Sessionless contacts are dialed to
    probe them.
- `note_peer_failure` tries a queued replacement first; otherwise removes a
  routed peer after `FAILURE_THRESHOLD` (2) failed requests/dials.
- `answer_contacts` (`src/core/mod.rs`) and `Query::closest` / `next_candidate`
  (`src/core/query.rs`) still rank strictly by XOR distance and take only the
  closest `K` entries (the vertical-sybil selection defense is not implemented
  yet).

Current simulations (`cargo run --example sybil_attack --features harness`):

- Vertical target eclipse: 44 Sybil / 280 total entries in honest tables, 16/16
  lookups still return only 8 Sybils. No honest entries were evicted; the
  simulations run in milliseconds, have no maintenance polling, and never
  reach the stale timeout. Eclipse is a **ranking** effect: grinded Sybil IDs
  are closer to the target than every honest node.
- Vertical bucket saturation: the victim's target buckets are filled from
  empty; later honest newcomers are rejected as `BucketFull` and bootstrapped
  against Sybils.

Scenario names use the vertical/horizontal taxonomy: `vertical-target-eclipse`
and `vertical-bucket-saturation` (legacy `sybil-*` names are accepted by the
parser). Programmatic vertical scenario coverage is being added as ignored
gap tests in `src/harness/attack.rs` covering early vs late joining, tight vs
spread placements, honest network size sweeps, and Sybil count sweeps.

## Mainline DHT approach

Sources: `pubky/mainline`:

- `docs/dht_size_estimate.md`
- `docs/censorship-resistance.md`
- `src/rpc/closest_nodes.rs`
- `src/common/routing_table.rs`

Mechanism:

1. Estimate DHT size `N` from the closest node distances found in lookups using
   order statistics / least squares:

   ```
   N_est = [k(k+1)(2k+1) / 6] * keyspace / sum(i * d_i) - 1
   ```

   (weighted least-squares fit of `E[D_i] = i * keyspace / (N + 1)`).

2. Compute the expected distance of the `k`-th node:

   ```
   edk = k * keyspace / N_est
   ```

3. `ClosestNodes::take_until_secure(previous_dht_size_estimate, avg_subnets)`
   selects nodes in distance order until:
   - at least `k` nodes are included,
   - the last distance is `>= edk`,
   - optionally, enough unique IPv4 /6 prefixes are covered.

   It can return **more than k** nodes. If a dense vertical Sybil cluster sits
   inside `edk`, selection continues past it and picks up honest nodes at
   typical distances.

4. Mainline uses the *previous* DHT size estimate, not the current query's
   polluted estimate, and aggregates estimates across many lookups.

### `E[D_1]` vs `E[D_k]`

Clarification from Eli Sohl's email thread:

- Vertical attack detection threshold: all `k` closest distances are inside the
  expected distance of the **first** honest node:
  `D_k < E[D_1] ≈ keyspace / N`.
  (Eli's blog post had a `>` typo here; the reply confirms the direction.)
- Selection/mitigation threshold: expand to the expected distance of the
  **k-th** node: `E[D_k] ≈ k * keyspace / N`.
  This is conservative and includes all honest nodes up to the expected k-th
  distance.

Relevant prior work:

- Eli Sohl, "A New Method for Estimating P2P Network Size" (2020) and
  "Sybil Defense" (2020); older 2017 post is superseded.
- Wang & Kangasharju, "Measuring Large-Scale Distributed Systems: Case of
  BitTorrent Mainline DHT" (P2P 2013).
- Wang et al., "Real-World Sybil Attacks in BitTorrent Mainline DHT"
  (horizontal / vertical / hybrid taxonomy).
- Recent IPFS measurement work also uses the same order-statistic least-squares
  size estimator.
- S/Kademlia and Whanau are different families (crypto-constrained IDs,
  disjoint paths), not density-estimation approaches.

## Admission / eviction thoughts

- For a fixed local node, Sybils clustered around a target `T` fall in the same
  routing bucket (usually exactly one bucket relative to the local ID). If that
  bucket is already full of responsive honest nodes, the current full-bucket
  rule already rejects them.
- If the bucket has free slots, Sybils occupy free space; they do not directly
  evict honest entries. The damage is done at lookup/result ranking, which
  secure selection must fix.
- Density-based admission/spacing rules are not robust alone: an attacker can
  grind IDs that are well-spaced *inside* a narrow interval that is still closer
  to the target than the closest honest node. They also risk rejecting honest
  churn and conflict with liveness-first Kademlia.
- The more important liveness fix is: ping before purge / ping least-recently-
  seen before full-bucket replacement, and keep responsive honest nodes.

## Circularity: estimating `N` and shaping the table

Problem: if the routing table is pruned to match `N_hat`, and `N_hat` is
estimated from the pruned table, the estimate is no longer identifiable. Under
a bucket cap `m_i ≈ N_hat * 2^-(i+1)`, every underestimate is a stable fixed
point: rejecting the excess candidates makes the table look exactly like size
`N_hat`. Overestimates self-correct downward because not enough candidates
arrive. Naive "smooth table -> re-estimate from table -> repeat" is therefore
biased low.

Conventional resolutions:

1. **Separate observation from control.** Maintain uncensored per-bucket
   observation counters/sketch of every confirmed node offer (including ones
   rejected by admission). Estimate `N` from that stream; use the curated table
   only for routing/selection. This is the cleanest practical fix.
2. **Censored-data / truncated likelihood.** If policy removes observations,
   include the rejection/censoring probability in the likelihood (Tobit-style),
   or use raw attempt counts to identify the upper tail.
3. **Joint objective with alternating optimization.**
   - EM / alternating minimization with latent "uniform honest component vs
     dense anomalous component" labels; node values are posterior weights.
   - IRLS / robust M-estimation (Huber / Tukey / trimmed likelihood): iterate
     weights and `N` estimate from one objective.
   - Iterative proportional fitting (IPF) / Sinkhorn / raking: reweight nodes
     so weighted bucket masses match expected `N * 2^-(i+1)`.
4. **Statistical mechanics / geometry analog to mesh relaxation.**
   Points (IDs) cannot move; only membership/weight can change. The analog is a
   weighted Voronoi / power diagram / capacity-constrained CVT: sites stay
   fixed while weights are relaxed to equalize cell mass.
   Gibbs / determinantal point processes provide repulsive point-set
   smoothing. For highline's dyadic buckets, IPF/soft weights are simpler than
   full DPP sampling.
5. **Cross-fitting / sample splitting** and confidence annealing: estimate on
   one stream, curate on another; make weights gentler when the estimate is
   uncertain (`beta` grows with confidence; posterior responsibilities do the
   same naturally).
6. **Off-policy / inverse-propensity weighting** if estimating from a selected
   subset; approximate because selection is adaptive and depends on the sample.

Practical shape for highline:

- Keep raw per-bucket offer counters (decayed/windowed) separate from
  `RoutingTable`.
- Estimate `N_hat` robustly (truncated binomial bucket model, trimmed/robust
  fit, or lookup-distance estimator); keep a conservatism/lower bound.
- Give each routed entry a soft value based on local density excess relative to
  `N_hat`; anneal penalty with confidence.
- Let values influence secure selection, query preference and stale-entry
  replacement; do not hard-evict responsive honest nodes purely for density
  (attacker can grind "better spaced" IDs and churn the table; breaks earlier
  liveness invariant). Trust/EigenTrust can later provide an independent
  eviction signal.
- The DHT-size-based estimator is mostly inflated by horizontal Sybils
  distributed across the keyspace (indistinguishable from real growth) or by
  using the current attacked lookup's distances. Localized vertical clusters
  should not inflate a robust bucket-based estimate, provided saturated buckets
  are treated as lower bounds and outlier buckets are trimmed.

## N-free within-bucket uniformity (latest idea)

Key observation: no DHT size estimate needed to check whether nodes in one
bucket look uniformly distributed.

- Bucket `i` is a dyadic interval of length `L_i = 2^(256 - i - 1)`; bucket 0
  is the half of the keyspace whose first bit differs from the local ID
  (`L_0 = 2^255`).
- Conditional on a bucket containing `m` honest nodes, their positions inside
  that bucket are i.i.d. uniform over its interval, independent of total `N`.
  So conditional spatial uniformity is scale-free and cannot be poisoned by
  Sybils unless they spread uniformly across the whole bucket.
- For `m` uniform points in interval length `L`:
  - expected order statistic position: `E[u_(j)] = j * L / (m + 1)`
  - expected consecutive / boundary gap: `L / (m + 1)`
  - `m = 20` gives `L / 21`, not `L / 20` (the user's `L/20` is the right
    ballpark).
- This is only an expectation: spacings of uniform points are Dirichlet(1,…,1)
  / exponential-like. Do not use a hard average-gap rule; it would reject
  normal honest clusters and turn the table artificially regular.
- Use a multiscale uniformity/discrepancy score instead:
  - recursively partition the bucket into dyadic sub-prefixes;
  - a sub-prefix at depth `r` should hold `m / 2^r` entries;
  - a dense sub-prefix reveals a cluster even when the Sybil nodes are evenly
    spaced *inside* the cluster (a compact cluster is still too dense relative
    to the whole bucket).
  - energy example:
    `D(S) = sum_prefix (count_prefix - m / 2^r)^2 / (m / 2^r)`
    or pairwise repulsion potential `sum -log(distance)`.
- For a candidate `x` and a replacement candidate `y` when full, compare
  `D(S)` vs `D(S - {y} + {x})`; both have the same `m`, so expected counts are
  identical and no `N` is involved. Accept only if the score improves beyond a
  statistical margin (or assign a soft value).
- If `m < K`, can reject/suppress candidates that create a statistically
  extreme cluster even without eviction; using `L/(m+1)` as the conditional
  null avoids assuming the bucket will be filled to `K`. A fixed capacity
  template `L/(K+1)` is an alternative if aiming for stratified coverage.
- Effect on vertical Sybils: to eclipse a target, `k` Sybils must sit inside
  roughly one honest nearest-neighbour region, creating ~`k`-fold local
  density excess. To hide from a multiscale test they must spread over the
  bucket at honest density, requiring roughly `k` times more identities (or
  filling the region uniformly at much higher cost). A target-specific cluster
  and uniform-bucket appearance are in direct tension.
- Caveats:
  - natural uniform random samples cluster; enforcing repulsion changes the
    table distribution from i.i.d. uniform to blue-noise/repulsive;
  - don't hard-evict responsive honest entries purely because they happen to be
    close; prefer soft values, admission rejection of statistically extreme
    clusters, and eviction only of stale/failing/low-trust entries;
  - once admission filters are applied, the surviving table is no longer an
    unbiased uniform sample; keep raw uncensored counts for the `N` estimator;
  - this complements secure `E[D_k]` selection: within-bucket uniformity is
    N-free and local (protects admission), while secure selection is global
    (protects lookup results even with a polluted table).

## Next implementation steps (candidate order)

1. ~~Maintenance correctness: ping before purge and before full-bucket
   replacement so responsive honest entries are not dropped on age alone.~~
   Implemented: maintenance probes before removal and full-bucket replacement
   queues one pending candidate until the oldest entry fails its probe.
2. Robust DHT size estimator with uncensored per-bucket observation counters
   separated from the routing table.
3. `secure_closest` / `take_until_secure` using `E[D_k]`, returning more than
   `K` contacts with a sane cap; apply to `answer_contacts`, query candidate
   frontier (`next_candidate`), and final query result selection
   (`Query::closest`), otherwise top-K ranking still eclipses and queries never
   visit honest nodes outside the Sybil frontier.
4. Optional soft-value / multiscale within-bucket uniformity for admission and
   stale replacement, with confidence-aware weight and no responsive-honest
   eviction.
5. Next layer after that: pre-trust / EigenTrust and horizontal attack
   detection (uniform Sybil fleet behaves like network growth).

## Simulation checks

- Ignored gap tests in `src/harness/attack.rs` cover vertical target eclipse
  early vs late joins, tight vs spread placement, honest network size sweeps,
  and Sybil count sweeps. Run them with
  `cargo test --features harness vertical_target_eclipse_gap -- --ignored`;
  they fail against the current unhardened table as intended.
- Target eclipse after secure selection: expect mixed honest/Sybil results, not
  16/16 all-attacker lookups; record both raw top-K and secure-selected sets.
- Query frontier actually contacts honest nodes beyond the Sybil cluster.
- DHT size estimate stability before/during/after vertical Sybil join; robust
  fit vs poisoned table.
- Bucket saturation: newcomers bootstrap with some honest contacts rather than
  100% Sybils.
- Adversarial spacing test: Sybils ground well-spaced inside target ball; should
  still be detected by multiscale density, and cost should be measured.
