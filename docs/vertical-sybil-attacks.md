# Vertical Sybil Attacks

Part of [Censorship Resistance](./censorship-resistance.md).

## Challenge

In a DHT, nodes store a piece of information with a redundancy factor `k`
(usually 20), meaning that a node tries to find the `k` closest nodes to a key
before storing the data at those nodes. Highline uses a 256-bit circular key
ring and selects the `k` closest endpoints by ring distance rather than the
XOR metric from [BEP_0005](https://www.bittorrent.org/beps/bep_0005.html); the
attack shape is the same.

This opens the door to vertical Sybil attacks: an attacker runs enough nodes
close to a target that a writer only writes to attacker-controlled nodes,
censoring the information for the rest of the network.

Consider a DHT of size `8` and `k=2` in a 16-slot keyspace:

```text
slot:       0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
DHT        | T |   |   | h1| h2|   | h3|   | h4|   | h5|   | h6|   | h7| h8|
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
```

If an attacker injects two even closer nodes that do not match the rest of the
network (a vertical Sybil cluster rather than a horizontal one):

```text
slot:       0   1   2   3   4   5   6   7   8   9  10  11  12  13  14  15
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+
attacked   | T | s1| s2| h1| h2|   | h3|   | h4|   | h5|   | h6|   | h7| h8|
           +---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+---+

T    lookup target
h_i  honest node
s_i  Sybil node
```

If we only store data at the closest `k=2` nodes, the data would only be stored
on attacker nodes and successfully censored.

## Uniform Distribution

The example and selection defense assume honest nodes are uniformly distributed
over the ID space. This follows from honest nodes having random IDs: Highline
endpoint IDs are derived from cryptographic keys, so honest nodes have no
reason to cluster around any particular target.

## Solution

### Expected distance to `k` (`E[D_k]`)

Using the [DHT size estimate](./dht_size_estimate.md), we estimate the expected
distance of the `k`-th closest honest node on the 256-bit ring:

```text
E[D_k] ≈ k / (2 * (N + 1))  of the full keyspace
```

For `8` honest nodes and `k=2`, `E[D_k]` is about `1/9` of the ring distance
from the target. An individual honest placement can vary, so this is a
statistical threshold rather than the exact position of an honest node.

```text
distance from target T, increasing outward (not to scale):

0  s1 s2 s3 ... sN              h1          h2          hK
|--[ dense Sybil cluster ]--|---|-----------|---- ... ---|------>  0.5
                                                          ^
                                                       E[D_K]
                                 expected distance of the k-th honest node
```

Selection stops once it has at least `k` nodes and the last selected node
reaches `E[D_k]`, so honest nodes beyond a close Sybil cluster remain in the
result.

### Covering the whole secure range

Simply expanding until `E[D_k]` is not enough if a large Sybil cluster sits
near the target. The first `k` nodes, and even the next few multiples of `k`,
can all belong to the cluster. Truncating that expanded set at a fixed resource
limit would just return more Sybils and never reach the honest nodes farther
out.

Highline instead treats the secure range as a set of equal-width distance
bands from the target out to the threshold. It always keeps the nearest `k`
nodes, then fills the remaining budget by taking the closest node from every
band before taking a second node from any band, and so on. Sparse bands do not
leave slots unused: leftover capacity is redistributed to bands with more
candidates. The result is deterministic, ordered by distance, and bounded in
size, while representing candidates across the whole secure range rather than
only the dense cluster near the target.

Highline does not rely on IP-prefix quotas or special secure node IDs for
vertical selection. It uses distance-band coverage over the entire secure
range: a cluster near the target can fill the closest bands, but it cannot
consume the slots available to farther bands, so honest nodes at other
distances remain in the result. This defense uses only the ring-distance
distribution, the same input needed to estimate `E[D_k]`.

The same rule applies to final query results, the query frontier, and
`FindNode` replies. The threshold is summarized robustly from recent lookup
samples, so isolated poisoned lookups do not collapse the secure range. With no
estimate yet, selection uses the maximum ring distance rather than trusting
the closest `k` nodes.

## Extreme Vertical Sybil Attacks

This mitigation assumes Sybil identities and nodes are free. It aims to remove
the advantage of targeting one narrow region, pushing attackers toward broader
coverage rather than making a small cluster expensive.

If an attacker fills every rank selected up to `E[D_k]`, secure selection has
no honest node left to expand into. That is no longer just a few ground IDs
next to the target: the attacker must fill all selected ranks across the
expected honest range around it. We treat the cost of that broader coverage as
a horizontal-attack question (see
[Horizontal Sybil Attacks](./horizontal-sybil-attacks.md)), not as something
vertical mitigation assumes.
