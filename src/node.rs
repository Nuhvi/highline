use std::net::Ipv4Addr;

use crate::fingerprint::Fingerprint;
use crate::id::{Distance, Position, Target};
use crate::ip_binding::{self, IpBinding};

/// Caller-supplied monotonic time unit.
pub type Tick = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node<Ip: IpBinding = Ipv4Addr> {
    /// Stable identity of the peer's TLS key.
    ///
    /// This survives IP changes and is the key used by local trust storage.
    /// It is not used directly in XOR distance or routing placement.
    id: Fingerprint,
    /// Canonical BEP42 routing position derived from `id` and `observed_ip`.
    position: Position,
    /// Source IP observed on the authenticated transport connection.
    observed_ip: Ip,
    last_seen: Tick,
}

impl<Ip: IpBinding> Node<Ip> {
    pub fn new(id: Fingerprint, observed_ip: Ip, last_seen: Tick) -> Self {
        let position = ip_binding::derive_position(id, observed_ip);
        Self {
            id,
            position,
            observed_ip,
            last_seen,
        }
    }

    pub fn id(&self) -> Fingerprint {
        self.id
    }

    pub fn observed_ip(&self) -> Ip {
        self.observed_ip
    }

    pub fn last_seen(&self) -> Tick {
        self.last_seen
    }

    /// XOR distance between this node and another node in the same family.
    pub fn distance_to(&self, other: &Self) -> Distance {
        let self_target = Target::from(self.position);
        let other_target = Target::from(other.position);
        self_target.distance_to(&other_target)
    }

    pub fn is_stale(&self, now: Tick, stale_after: Tick) -> bool {
        now.saturating_sub(self.last_seen) > stale_after
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip_binding::{
        generate_for_ipv4, generate_for_ipv6, is_valid_for_ipv4, is_valid_for_ipv6,
    };
    use std::net::Ipv6Addr;

    fn fingerprint(byte: u8) -> Fingerprint {
        Fingerprint::from_bytes([byte; 32])
    }

    #[test]
    fn default_ip_is_ipv4() {
        let ip = Ipv4Addr::new(203, 0, 113, 10);
        let id = fingerprint(0x11);
        let node: Node = Node::new(id, ip, 0);

        assert_eq!(node.id(), id);
        assert_eq!(node.observed_ip(), ip);
        assert_eq!(node.position, generate_for_ipv4(ip, id.position_seed()));
        assert!(is_valid_for_ipv4(&node.position, ip));
        assert_eq!(node.distance_to(&node).leading_zeros(), 256);
    }

    #[test]
    fn position_is_deterministic_per_fingerprint_and_ip() {
        let ip = Ipv4Addr::new(203, 0, 113, 10);
        let id = fingerprint(0x11);

        let first = Node::new(id, ip, 1);
        let second = Node::new(id, ip, 2);

        assert_eq!(first.position, second.position);
        assert_eq!(first.distance_to(&second).leading_zeros(), 256);
        assert_ne!(first.last_seen(), second.last_seen());
    }

    #[test]
    fn position_changes_with_ip_or_fingerprint() {
        let ip_a = Ipv4Addr::new(203, 0, 113, 10);
        let ip_b = Ipv4Addr::new(198, 51, 100, 20);

        let node_a = Node::new(fingerprint(0x11), ip_a, 0);
        let other_ip = Node::new(fingerprint(0x11), ip_b, 0);
        let other_fingerprint = Node::new(fingerprint(0x22), ip_a, 0);

        assert_ne!(node_a.position, other_ip.position);
        assert_ne!(node_a.position, other_fingerprint.position);
        assert_ne!(node_a.distance_to(&other_ip).leading_zeros(), 256);
        assert_eq!(
            node_a.distance_to(&other_fingerprint),
            other_fingerprint.distance_to(&node_a)
        );
    }

    #[test]
    fn ipv6_node_derives_valid_position() {
        let ip: Ipv6Addr = "2001:db8:1234:5678:9abc:def0:1234:5678".parse().unwrap();
        let id = fingerprint(0x11);
        let node: Node<Ipv6Addr> = Node::new(id, ip, 0);

        assert_eq!(node.id(), id);
        assert_eq!(node.observed_ip(), ip);
        assert_eq!(node.position, generate_for_ipv6(ip, id.position_seed()));
        assert!(is_valid_for_ipv6(&node.position, ip));
    }

    #[test]
    fn staleness_uses_caller_supplied_time() {
        let node = Node::new(fingerprint(0x11), Ipv4Addr::LOCALHOST, 10);

        assert!(!node.is_stale(100, 90));
        assert!(node.is_stale(101, 90));
        assert!(!node.is_stale(5, 90));
    }
}
