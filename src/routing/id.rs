//! 256-bit keyspace identifiers and wrapping arithmetic.

use std::fmt::{self, Debug, Display, Formatter};
use std::ops::{Add, Sub};
use std::str::FromStr;

use iroh_base::EndpointId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const ID_LEN: usize = 32;

/// A 256-bit keyspace value: a node ID, query target, or content hash.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id([u8; ID_LEN]);

impl Id {
    pub const ZERO: Self = Self([0; ID_LEN]);

    pub const fn from_bytes(bytes: [u8; ID_LEN]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0
    }

    /// Circular numeric distance on the 256-bit ring, represented by the
    /// leading 128 bits of the full-width distance.
    pub fn distance_to(&self, other: &Self) -> u128 {
        super::distance::distance_to(self, other)
    }

    /// Shortest circular distance between two IDs on the full-width ring.
    ///
    /// Unlike [`Self::distance_to`], this keeps all 256 bits rather than
    /// truncating to the leading 128-bit numeric representation.
    pub fn ring_distance_to(&self, other: &Self) -> Self {
        (*self - *other).min(*other - *self)
    }

    /// Ring offset ID for a `u128` distance in the leading 128 bits.
    ///
    /// Callers handle values beyond `MAX_DISTANCE`.
    pub(crate) fn offset(distance: u128) -> Self {
        let mut bytes = [0u8; ID_LEN];
        bytes[..ID_LEN / 2].copy_from_slice(&distance.to_be_bytes());
        Self(bytes)
    }
}

impl From<EndpointId> for Id {
    fn from(id: EndpointId) -> Self {
        Self(*id.as_bytes())
    }
}

impl From<Id> for EndpointId {
    fn from(id: Id) -> Self {
        EndpointId::from_bytes(id.as_bytes()).expect("Id is a valid endpoint public key")
    }
}

// === Arithmetic ===

impl Add for Id {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        let mut out = [0u8; ID_LEN];
        let mut carry = 0u16;
        for index in (0..ID_LEN).rev() {
            let sum = u16::from(self.0[index]) + u16::from(rhs.0[index]) + carry;
            out[index] = sum as u8;
            carry = sum >> 8;
        }
        Self(out)
    }
}

impl Sub for Id {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        let mut out = [0u8; ID_LEN];
        let mut borrow = 0i16;
        for index in (0..ID_LEN).rev() {
            let difference = i16::from(self.0[index]) - i16::from(rhs.0[index]) - borrow;
            if difference < 0 {
                out[index] = (difference + 256) as u8;
                borrow = 1;
            } else {
                out[index] = difference as u8;
                borrow = 0;
            }
        }
        Self(out)
    }
}

// === Serde ===

impl Serialize for Id {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if serializer.is_human_readable() {
            serializer.serialize_str(&self.to_string())
        } else {
            self.0.serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        if deserializer.is_human_readable() {
            let text = String::deserialize(deserializer)?;
            text.parse().map_err(serde::de::Error::custom)
        } else {
            <[u8; ID_LEN]>::deserialize(deserializer).map(Self)
        }
    }
}

impl Debug for Id {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Id(")?;
        write_hex(self.as_bytes(), f)?;
        f.write_str(")")
    }
}

impl Display for Id {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_hex(self.as_bytes(), f)
    }
}

impl FromStr for Id {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_hex(s).map(Self)
    }
}

// === Hex parsing and formatting ===

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseIdError {
    InvalidLength { expected: usize, got: usize },
    InvalidHex { index: usize, byte: u8 },
}

impl Display for ParseIdError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLength { expected, got } => {
                write!(f, "id must be {expected} hex characters, got {got}")
            }
            Self::InvalidHex { index, byte } => {
                write!(f, "invalid hex character at byte {index}: 0x{byte:02x}")
            }
        }
    }
}

impl std::error::Error for ParseIdError {}

fn parse_hex(bytes: &str) -> Result<[u8; ID_LEN], ParseIdError> {
    let chars = bytes.as_bytes();
    if chars.len() != ID_LEN * 2 {
        return Err(ParseIdError::InvalidLength {
            expected: ID_LEN * 2,
            got: bytes.chars().count(),
        });
    }

    let mut out = [0u8; ID_LEN];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi_index = index * 2;
        let lo_index = hi_index + 1;
        let hi = hex_nibble(chars[hi_index]).ok_or(ParseIdError::InvalidHex {
            index: hi_index,
            byte: chars[hi_index],
        })?;
        let lo = hex_nibble(chars[lo_index]).ok_or(ParseIdError::InvalidHex {
            index: lo_index,
            byte: chars[lo_index],
        })?;
        *slot = hi << 4 | lo;
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn write_hex(bytes: &[u8; ID_LEN], f: &mut Formatter<'_>) -> fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    #[test]
    fn id_math_wraps_modulo_keyspace() {
        let mut one_bytes = [0u8; ID_LEN];
        one_bytes[ID_LEN - 1] = 1;
        let one = Id::from_bytes(one_bytes);
        let max = Id::from_bytes([0xff; ID_LEN]);

        assert_eq!(Id::ZERO - max, one);
        assert_eq!(max - max, Id::ZERO);
        assert_eq!(one - one, Id::ZERO);
    }

    #[test]
    fn bytes_conversion_roundtrip() {
        let bytes = [0x5a; ID_LEN];
        let target = Id::from_bytes(bytes);
        assert_eq!(target.as_bytes(), &bytes);
        assert_eq!(target, Id(bytes));
    }

    #[test]
    fn endpoint_id_converts_to_id_without_hashing() {
        let endpoint = SecretKey::from_bytes(&[0x7a; 32]).public();
        let id = Id::from(endpoint);

        assert_eq!(id.as_bytes(), endpoint.as_bytes());
        assert_eq!(Id::from(endpoint).distance_to(&id), 0);
    }

    #[test]
    fn hex_roundtrip() {
        let hex = "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401000000000000000000000001";

        let id: Id = hex.parse().unwrap();
        assert_eq!(id.to_string(), hex);
        assert_eq!(format!("{id:?}"), format!("Id({hex})"));
    }

    #[test]
    fn invalid_hex_is_rejected() {
        assert!(matches!(
            Id::from_str("abc"),
            Err(ParseIdError::InvalidLength {
                expected: 64,
                got: 3
            })
        ));
        assert!(matches!(
            Id::from_str(&"z".repeat(64)),
            Err(ParseIdError::InvalidHex { index: 0, .. })
        ));
    }

    #[test]
    fn unicode_id_is_rejected_without_panicking() {
        assert!(Id::from_str("aéa").is_err());
    }

    #[test]
    fn plus_sign_is_not_a_hex_digit() {
        assert!(matches!(
            Id::from_str(&"+0".repeat(32)),
            Err(ParseIdError::InvalidHex {
                index: 0,
                byte: b'+'
            })
        ));
    }

    #[test]
    fn odd_number_of_characters_is_rejected() {
        assert!(matches!(
            Id::from_str("abc"),
            Err(ParseIdError::InvalidLength { .. })
        ));
    }

    #[test]
    fn json_encoding_is_hex_string() {
        let hex = "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401000000000000000000000001";
        let id: Id = hex.parse().unwrap();

        assert_eq!(serde_json::to_string(&id).unwrap(), format!("\"{hex}\""));
        assert_eq!(
            serde_json::from_str::<Id>(&format!("\"{hex}\"")).unwrap(),
            id
        );
        assert!(serde_json::from_str::<Id>("\"not-hex\"").is_err());
    }

    #[test]
    fn postcard_encoding_is_raw_key_bytes() {
        let bytes = [0x5a; ID_LEN];
        assert_eq!(postcard::to_vec(&Id::from_bytes(bytes)).unwrap(), bytes);
    }

    #[test]
    fn addition_wraps_modulo_keyspace() {
        let max = Id::from_bytes([0xff; ID_LEN]);
        let one = Id::from_bytes({
            let mut bytes = [0u8; ID_LEN];
            bytes[ID_LEN - 1] = 1;
            bytes
        });
        assert_eq!(max + one, Id::ZERO);
        assert_eq!(Id::ZERO + one, one);
    }
}
