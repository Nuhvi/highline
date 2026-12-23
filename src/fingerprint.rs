use std::fmt::{self, Debug, Display, Formatter};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FINGERPRINT_LEN: usize = 32;

const POSITION_SEED_DOMAIN: &[u8] = b"highline position seed v1";

/// Stable identity of a peer's TLS key.
///
/// This is the SHA-256 digest of the leaf certificate's SubjectPublicKeyInfo
/// DER. It identifies the key across IP changes and is not part of the DHT
/// keyspace, so it is never used for XOR distance or routing placement.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Fingerprint([u8; FINGERPRINT_LEN]);

impl Fingerprint {
    pub const fn from_bytes(bytes: [u8; FINGERPRINT_LEN]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; FINGERPRINT_LEN] {
        &self.0
    }

    pub const fn into_bytes(self) -> [u8; FINGERPRINT_LEN] {
        self.0
    }

    /// Derive the deterministic BEP42 entropy used for routing positions.
    ///
    /// The domain separator keeps this derivation distinct from any other use
    /// of the fingerprint bytes.
    pub fn position_seed(self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(POSITION_SEED_DOMAIN);
        hasher.update(self.0);
        hasher.finalize().into()
    }
}

fn write_hex(bytes: &[u8; FINGERPRINT_LEN], f: &mut Formatter<'_>) -> fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

impl Debug for Fingerprint {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(")?;
        write_hex(self.as_bytes(), f)?;
        f.write_str(")")
    }
}

impl Display for Fingerprint {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_hex(self.as_bytes(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_conversion_roundtrip() {
        let bytes = [0x5a; FINGERPRINT_LEN];
        let fingerprint = Fingerprint::from_bytes(bytes);

        assert_eq!(fingerprint.as_bytes(), &bytes);
        assert_eq!(fingerprint.into_bytes(), bytes);
    }

    #[test]
    fn postcard_encoding_is_raw_bytes() {
        let bytes = [0xa5; FINGERPRINT_LEN];
        let fingerprint = Fingerprint::from_bytes(bytes);

        assert_eq!(postcard::to_vec(&fingerprint).unwrap(), bytes);
    }

    #[test]
    fn hex_formatting() {
        let hex = "5a".repeat(FINGERPRINT_LEN);
        let fingerprint = Fingerprint::from_bytes([0x5a; FINGERPRINT_LEN]);

        assert_eq!(fingerprint.to_string(), hex);
        assert_eq!(format!("{fingerprint:?}"), format!("Fingerprint({hex})"));
    }

    #[test]
    fn position_seed_is_deterministic_and_fingerprint_specific() {
        let first = Fingerprint::from_bytes([0x11; FINGERPRINT_LEN]);
        let second = Fingerprint::from_bytes([0x22; FINGERPRINT_LEN]);

        assert_eq!(first.position_seed(), first.position_seed());
        assert_ne!(first.position_seed(), second.position_seed());
    }
}
