# DHT Size Estimation

This document describes the DHT size estimation used in Highline, in the
context of [Sybil Resistance](./vertical-sybil-attacks.md).

To run the estimation simulation from the repository root:

```sh
cd ./docs/simulation
cargo run
```

## How does it work?

To estimate the DHT size accurately, take as many lookups as you can at
uniformly distributed targets and combine the estimates from their responding
nodes.

Consider a DHT with a 4-bit key space (`16` slots). A lookup target sits at
slot `0`, and the distance to the target is the slot number. For a uniform
distribution of `8` nodes, the closest nodes might look like this:

```text
slot:       0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
full DHT   | T |   | n1| n2|   | n3|   |   | n4|   |   | n5|   | n6| n7| n8|
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+

T    lookup target
n_i  i-th closest node to the target
```

A lookup only returns a partial view of the network. As expected from the
routing table, you see exponentially fewer nodes further from the target than
closer to it:

```text
slot:       0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
lookup     | T |   | n1| n2|   | n3|   |   | n4|   |   | n5|   |   |   |   |
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
```

Seeing one node `n1` at distance `d1 = 2` in a 16-slot keyspace suggests that the
DHT might contain about `16 / 2 = 8` nodes, since the full keyspace is 8 times
that distance. 

Similarly, seeing two nodes where the second is at distance
`d2 = 3` suggests roughly `2 * 16 / 3 ≈ 11` nodes. More generally, the `i`-th
closest node at distance `di` gives the estimate `en_i = i * D / di`.

Repeating this estimate up to the routing table's `k` bucket size and
combining the per-node estimates gives a more accurate DHT size estimate.

## Formula

The estimated DHT size at each distance `d_i` is:

```text
en_i = i * d_max / d_i
```

where `i` is the count of nodes discovered until this distance and `d_max` is
the size of the key space.

The final DHT size estimation is the least-squares fit across
`en_1, en_2, ..., en_n`.

## Simulation

Running this [simulation](./simulation/src/main.rs) for 2 million nodes after
16 lookups produces:

- Mean estimate: 2,123,314 nodes
- Standard deviation: 7%
- 95% confidence interval: +-14%

This means that after 12 lookups, you can be confident you are not
overestimating the DHT size by more than roughly 10%. In practice you are more
likely underestimating it slightly because of limitations in real networks.

![Distribution of estimated DHT size after 4 lookups](./images/plot.png)

The standard deviation follows a power law,
`stddev = 0.281 * lookups^-0.529`. After only 4 lookups, the 95% confidence
interval is about +-28%.

![Standard deviation vs. number of lookups](./images/standard-deviation-vs-lookups.png)

### Estimate quality at smaller sizes

Highline is a new DHT and is expected to stay much smaller than Mainline for a
long time while bootstrapping. Running the same 16-lookup simulation at 2,000,
200, and 20 nodes gives mean estimates of 2,127, 210, and 20 with standard
deviations of 7%, 6%, and 1% — comparable to or better than the 2-million-node
baseline. The estimate is therefore not less accurate at smaller sizes. (At 20
nodes, `k = 20`, so the network is small enough that a lookup sees essentially
all of it.)

## Mapping simulation to real networks

The simulation's mean estimate slightly overestimates the true simulated size,
while real networks are expected to bias in the opposite direction: real
networks are not perfect.

The main error factor cannot be hard-coded because it depends on the response
rate of the nodes you query. The more requests time out before you get a
response, the more nodes you miss, and the smaller your DHT size estimate will
be. This is an error on the conservative side. There is no realistic factor
that would distort the result in the direction of overestimating the DHT size.

## Acknowledgment

This size estimation was based on
[A New Method for Estimating P2P Network Size](./references/dht-size-estimation.html)
(archived copy of the original post).
