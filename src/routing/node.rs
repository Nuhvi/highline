//! One routed node and when the local table last confirmed direct contact.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::id::Id;

/// One routed node and when this table last confirmed direct contact with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    id: Id,
    last_seen: Duration,
}

impl Node {
    pub(crate) fn new(id: Id, last_seen: Duration) -> Self {
        Self { id, last_seen }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    pub fn last_seen(&self) -> Duration {
        self.last_seen
    }

    pub(crate) fn set_last_seen(&mut self, last_seen: Duration) {
        self.last_seen = last_seen;
    }
}
