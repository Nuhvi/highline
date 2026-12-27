# Censorship Resistance

## Overview

DHTs are susceptible to Sybil attacks, and by extension censorship. This
document describes the problem and Highline's mitigations.

[Real-World Sybil Attacks in BitTorrent Mainline DHT](https://www.cl.cam.ac.uk/~lw525/publications/security.pdf)
divides Sybil attacks into **vertical** and **horizontal** attacks:

- [Vertical Sybil Attacks](./vertical-sybil-attacks.md) flood a targeted region
  of the ID space to censor specific keys/info-hashes.
- [Horizontal Sybil Attacks](./horizontal-sybil-attacks.md) flood the entire
  network with Sybil identities.

Our vertical defense expands selection past dense clusters. Our horizontal
defense is the planned EigenTrust / web-of-trust layer. A system is resistant
to censorship when resisting horizontal Sybil attacks costs much less than
sustaining them.

We aim higher: Highline should be safe at any network size, with security
depending on trust graph quality rather than Mainline-scale adoption of
millions of nodes.

### Non Goals

We will not discuss extreme censorship such as filtering BitTorrent-shaped packets 
or specific info hashes at the ISP level. Unlike Mainline, Highline uses QUIC with TLS 
via iroh rather than plain UDP, so protocol-shape filtering does not directly apply.

We also will not focus on attacks against bootstrapping nodes or DNS seeds:
nodes can cache previous DHT state on disk, discover replacement bootstrap
nodes out of band, and still converge.

We take discovery of honest nodes for granted. If an attacker can undermine the
routing layer or disrupt honest nodes enough that the closest honest nodes are
never found, a vertical Sybil attack can succeed with less-close peers; we do
not model that here.

We will also not discuss privacy attacks such as placing nodes in ID
ranges to read everyone's queries. Although iroh's authenticated QUIC/TLS
transport raises the bar, users wanting query privacy should use a VPN or a
trusted HTTPS relay.

## Conclusion

DHTs cannot be made immune to Sybil nodes or traffic snooping, but disrupting
a large network remains hard. Highline's vertical defense combines distance
estimation, expanded secure selection, and liveness-aware routing maintenance.
Because we do not rely on IP rate limiting or BEP_0042, horizontal defense
rests on the still-in-progress EigenTrust / permissioned web-of-trust layer.
We do not want security to depend on massive adoption: Highline should remain
resistant at any size as long as trust graph quality holds and acquiring trust
costs more than running Sybils.
