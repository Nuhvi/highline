# Vertical Sybil Attacks

Part of [Censorship Resistance](./censorship-resistance.md).

## The attack

A DHT stores each value on the `k` nodes closest to its key (usually `k = 20`).
In a **vertical Sybil attack**, the attacker crowds the space around one key
with its own nodes, so that all `k` closest nodes are attacker-controlled.
Writes for that key then reach only the attacker, who can censor the value from
the rest of the network.

Highline measures closeness as distance on a 256-bit circular key ring, not with
the XOR metric of [BEP_0005](https://www.bittorrent.org/beps/bep_0005.html). The
attack has the same shape under both.

### Example

Take a 16-slot ring with 8 honest nodes, `k = 2`, and a target key `T`:

```text
slot:     0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
        +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
honest  | h1|   | h2|   | h3| h4|   | T |   |   | h5| h6|   | h7|   | h8|
        +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
```

The attacker adds two nodes right next to `T`:

```text
slot:     0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
        +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
attack  | h1|   | h2|   | h3| h4| s1| T | s2|   | h5| h6|   | h7|   | h8|
        +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+

T = target key    h = honest node    s = Sybil node
```

Both of the closest nodes are now Sybils. A writer that stores on only those two
loses the value to the attacker.

## Assumption: honest IDs are uniform

Endpoint IDs are derived from cryptographic keys, so honest nodes are spread
uniformly over the ring and have no reason to cluster around any key. A dense
cluster is therefore anomalous, and the defense relies on this.

## Defense

### Step 1: Estimate how far honest nodes should be

Given a [network size estimate](./dht_size_estimate.md) of `N` honest nodes, the
expected ring distance from a target to the `k`-th closest honest node, as a
fraction of the full keyspace, is:

```text
E[D_k] ≈ k / (2 * (N + 1))
```

The factor of 2 is there because nodes on both sides of the target count. In the
example (`N = 8`, `k = 2`), `E[D_k] = 1/9`, or about 1.8 slots.

`E[D_k]` marks the edge of the **secure range**. It is a statistical threshold:
any particular honest node may sit closer or farther.

```text
distance from T (not to scale)

0                                           E[D_k]               0.5
|-- s s s s s --|----- h ------ h ------------|------- h ---------|
  Sybil cluster
|<------------- secure range ---------------->|
```

Selection always includes at least `k` nodes and continues through the first
node at or beyond `E[D_k]`. This carries it past a small Sybil cluster. In the
example, it takes `s1` and `s2`, then continues to `h4`.

### Step 2: Cover the whole range within a fixed budget

If the distance-ordered selection through `E[D_k]` fits within the `4k` node
budget, it is returned directly. Otherwise a large Sybil cluster could fill the
budget before expansion reaches any honest node.

In that case Highline splits the selected range into `k` equal-width bands and
always keeps the nearest `k` nodes. It fills the remaining `4k - k` slots by
taking candidates in order of their within-band rank: position 1 from each band,
then position 2, and so on. Already-kept nodes count toward their band's
positions, ties go to the closer band and then distance, and a band that runs
out of candidates passes its unused turns to denser bands. The result is ordered
by distance then endpoint ID and independent of input order.

Here `k = 2`, so there are two bands and the budget is `4k = 8` nodes. Suppose 8
Sybils sit in band 0 and 4 honest nodes sit in band 1:

```text
                T                      E[D_k]/2                  E[D_k]
                |--------- band 0 ---------|--------- band 1 ---------|
nodes           s1 s2 s3 s4 s5 s6 s7 s8     h1   h2   h3   h4
in-band rank     1  2  3  4  5  6  7  8      1    2    3    4
picked          K  K  x  x  .  .  .  .      x    x    x    x
closest 8       x  x  x  x  x  x  x  x      .    .    .    .   0 honest
secure          x  x  x  x  .  .  .  .      x    x    x    x   4 honest
```

`K` = the `k` nearest nodes, always kept. `x` = picked. `.` = not picked. The
kept nodes `s1` and `s2` already occupy positions 1 and 2 in band 0, so band 1's
positions 1 and 2 (`h1`, `h2`) are taken before more nodes from band 0. At
position 3, the closer band wins the tie: `s3` (band 0) is taken before `h3`
(band 1). The result holds 4 Sybils and 4 honest nodes, while taking the plain
closest 8 returns only Sybils.

### Where it applies

The same selection rule governs:

- final query results
- the query frontier
- `FindNode` replies

The threshold is the median of the last 32 per-lookup radius estimates, so a
minority of poisoned lookups does not collapse the secure range. With no samples
yet, the radius is the maximum distance (half the ring), so selection spans the ring
up to its `4k` budget rather than trusting only the closest `k` nodes.

## Limits

This mitigation assumes that identities and nodes are free. Its goal is not to
make a small cluster expensive, but to remove the payoff from targeting one
narrow region.

An attacker who fills every selected rank up to `E[D_k]` leaves no honest node
to select. That requires coverage across the expected honest range, not just a
few IDs next to the target. The cost of such broader coverage is treated in
[Horizontal Sybil Attacks](./horizontal-sybil-attacks.md).

