use std::net::IpAddr;

use crate::id::NodeId;
use crate::ip_binding;

/// Caller-supplied monotonic time unit.
pub type Tick = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    /// Source IP observed on the authenticated transport connection.
    pub observed_ip: IpAddr,
    pub last_seen: Tick,
}

impl Node {
    pub fn new(id: NodeId, observed_ip: IpAddr, last_seen: Tick) -> Self {
        Self {
            id,
            observed_ip,
            last_seen,
        }
    }

    pub fn is_secure(&self) -> bool {
        ip_binding::is_valid_for_ip(&self.id, self.observed_ip)
    }

    pub fn is_stale(&self, now: Tick, stale_after: Tick) -> bool {
        now.saturating_sub(self.last_seen) > stale_after
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip_binding::generate_for_ip;
    use std::net::Ipv4Addr;

    #[test]
    fn public_node_requires_valid_ip_binding() {
        let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
        let valid_id = generate_for_ip(ip, [0x55; 32]);
        let invalid_id = NodeId::from_bytes([0; 32]);

        assert!(Node::new(valid_id, ip, 0).is_secure());
        assert!(!Node::new(invalid_id, ip, 0).is_secure());
    }

    #[test]
    fn local_node_is_exempt_from_binding() {
        let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));
        let arbitrary = NodeId::from_bytes([0; 32]);

        assert!(Node::new(arbitrary, ip, 0).is_secure());
    }

    #[test]
    fn staleness_uses_caller_supplied_time() {
        let node = Node::new(
            NodeId::from_bytes([0; 32]),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            10,
        );

        assert!(!node.is_stale(100, 90));
        assert!(node.is_stale(101, 90));
        assert!(!node.is_stale(5, 90));
    }
}
