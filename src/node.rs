use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use crate::id::{Distance, Target};

/// A Highline node identity.
///
/// The node ID is the iroh endpoint ID, an Ed25519 public key. It is stable
/// across address changes and is the only identity needed by protocol and
/// trust state. A node does not carry addresses, routing positions, or a live
/// transport endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Node {
    id: EndpointId,
}

impl Node {
    pub const fn new(id: EndpointId) -> Self {
        Self { id }
    }

    pub const fn id(&self) -> EndpointId {
        self.id
    }

    /// XOR distance from this node's ID to another node's ID.
    pub fn distance_to(&self, other: &Self) -> Distance {
        self.distance_to_target(&Target::from(other.id))
    }

    /// XOR distance from this node's ID to an arbitrary keyspace target.
    pub fn distance_to_target(&self, target: &Target) -> Distance {
        Target::from(self.id).distance_to(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn identity(byte: u8) -> EndpointId {
        SecretKey::from_bytes(&[byte; 32]).public()
    }

    #[test]
    fn node_is_only_an_endpoint_id() {
        let id = identity(0x11);
        let node = Node::new(id);

        assert_eq!(node.id(), id);
        assert_eq!(Node::new(id), node);
    }

    #[test]
    fn identical_nodes_have_zero_distance() {
        let node = Node::new(identity(0x11));

        assert_eq!(node.distance_to(&node).leading_zeros(), 256);
    }

    #[test]
    fn distance_is_symmetric_and_depends_only_on_endpoint_id() {
        let first = Node::new(identity(0x11));
        let second = Node::new(identity(0x22));

        assert_eq!(first.distance_to(&second), second.distance_to(&first));
        assert!(first.distance_to(&second).leading_zeros() < 256);
        assert_eq!(
            first.distance_to_target(&Target::from(second.id())),
            first.distance_to(&second)
        );
    }
}
