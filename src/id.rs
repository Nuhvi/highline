use std::fmt::{self, Debug, Display, Formatter};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const ID_LEN: usize = 32;

/// Shared 256-bit backing representation. Public wrappers give it meaning.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
struct Bytes32([u8; ID_LEN]);

impl Bytes32 {
    const ZERO: Self = Self([0; ID_LEN]);

    fn xor(&self, other: &Self) -> Self {
        let mut out = [0u8; ID_LEN];
        for (slot, (a, b)) in out.iter_mut().zip(self.0.iter().zip(other.0.iter())) {
            *slot = a ^ b;
        }
        Self(out)
    }

    fn leading_zeros(&self) -> u16 {
        for (index, &byte) in self.0.iter().enumerate() {
            if byte != 0 {
                return index as u16 * 8 + byte.leading_zeros() as u16;
            }
        }
        256
    }
}

/// A position in the 256-bit DHT keyspace: lookup targets, content hashes, etc.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Target(Bytes32);

/// A node's routing position in the 256-bit DHT keyspace.
///
/// Derived from the observed IP address using BEP42 and used for XOR distance
/// and routing placement. It changes when the observed IP changes and is
/// separate from the stable [`crate::Fingerprint`] used for authentication and
/// trust.
///
/// Kept separate from [`Target`] because IP-derived validation applies to node
/// positions, not arbitrary lookup targets.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Position(Bytes32);

/// XOR distance between two keyspace values.
///
/// Ordering is lexicographic over the big-endian XOR bytes, so smaller values
/// are closer.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Distance(Bytes32);

impl Target {
    pub const ZERO: Self = Self(Bytes32::ZERO);

    pub const fn from_bytes(bytes: [u8; ID_LEN]) -> Self {
        Self(Bytes32(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0.0
    }

    pub const fn into_bytes(self) -> [u8; ID_LEN] {
        self.0.0
    }

    pub fn distance_to(&self, other: &Self) -> Distance {
        Distance(self.0.xor(&other.0))
    }
}

impl Position {
    pub const fn from_bytes(bytes: [u8; ID_LEN]) -> Self {
        Self(Bytes32(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0.0
    }

    pub const fn into_bytes(self) -> [u8; ID_LEN] {
        self.0.0
    }

    pub const fn into_target(self) -> Target {
        Target(self.0)
    }

    pub fn distance_to(&self, target: &Target) -> Distance {
        Distance(self.0.xor(&target.0))
    }
}

impl From<Position> for Target {
    fn from(id: Position) -> Self {
        id.into_target()
    }
}

impl Distance {
    pub const MAX: Self = Self(Bytes32([u8::MAX; ID_LEN]));

    pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0.0
    }

    pub const fn into_bytes(self) -> [u8; ID_LEN] {
        self.0.0
    }

    pub fn leading_zeros(&self) -> u16 {
        self.0.leading_zeros()
    }
}

fn write_hex(bytes: &[u8; ID_LEN], f: &mut Formatter<'_>) -> fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

impl Debug for Target {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Target(")?;
        write_hex(self.as_bytes(), f)?;
        f.write_str(")")
    }
}

impl Display for Target {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_hex(self.as_bytes(), f)
    }
}

impl Debug for Position {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Position(")?;
        write_hex(self.as_bytes(), f)?;
        f.write_str(")")
    }
}

impl Display for Position {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_hex(self.as_bytes(), f)
    }
}

impl Debug for Distance {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("Distance(")?;
        write_hex(self.as_bytes(), f)?;
        f.write_str(")")
    }
}

impl Display for Distance {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_hex(self.as_bytes(), f)
    }
}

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
            got: chars.len(),
        });
    }

    let mut out = [0u8; ID_LEN];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi_index = index * 2;
        let lo_index = hi_index + 1;
        let hi_byte = chars[hi_index];
        let lo_byte = chars[lo_index];
        let hi = hex_nibble(hi_byte).ok_or(ParseIdError::InvalidHex {
            index: hi_index,
            byte: hi_byte,
        })?;
        let lo = hex_nibble(lo_byte).ok_or(ParseIdError::InvalidHex {
            index: lo_index,
            byte: lo_byte,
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

impl FromStr for Target {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_hex(s).map(Self::from_bytes)
    }
}

impl FromStr for Position {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_hex(s).map(Self::from_bytes)
    }
}

impl FromStr for Distance {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_hex(s).map(|bytes| Self(Bytes32(bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xor_and_distance_ordering() {
        let zero = Target::ZERO;
        let farthest = Target::from_bytes([0x80; ID_LEN]);
        let closest = Target::from_bytes([
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1,
        ]);

        let farthest_distance = zero.distance_to(&farthest);
        let closest_distance = zero.distance_to(&closest);

        assert_eq!(farthest_distance.leading_zeros(), 0);
        assert_eq!(closest_distance.leading_zeros(), 255);
        assert!(closest_distance < farthest_distance);
    }

    #[test]
    fn identical_values_have_zero_distance() {
        let target = Target::from_bytes([0x42; ID_LEN]);
        let distance = target.distance_to(&target);

        assert_eq!(distance.leading_zeros(), 256);
        assert_eq!(distance.as_bytes(), &[0u8; ID_LEN]);
    }

    #[test]
    fn distance_to_known_id() {
        // Mainline test vectors, zero-extended from 20 to 32 bytes. Only the
        // leading XOR bits affect the leading-zero count.
        let id = "0639a1e24fbb8ab277df033476ab0de10fab3bdc000000000000000000000000"
            .parse::<Target>()
            .unwrap();
        let target = "035b1aeb9737ade1a80933594f405d3f772aa08e000000000000000000000000"
            .parse::<Target>()
            .unwrap();

        // Mainline expresses this as distance 155 in a 160-bit keyspace
        // (160 - 5 leading zero bits).
        assert_eq!(id.distance_to(&target).leading_zeros(), 5);
    }

    #[test]
    fn distance_to_furthest_is_max() {
        let zero = Target::ZERO;
        let furthest = Target::from_bytes([0xff; ID_LEN]);
        let distance = zero.distance_to(&furthest);

        assert_eq!(distance, Distance::MAX);
        assert_eq!(distance.leading_zeros(), 0);
    }

    #[test]
    fn bytes_conversion_roundtrip() {
        let bytes = [0x5a; ID_LEN];
        let target = Target::from_bytes(bytes);
        assert_eq!(target.as_bytes(), &bytes);
        assert_eq!(target.into_bytes(), bytes);

        let node_id = Position::from_bytes(bytes);
        assert_eq!(node_id.as_bytes(), &bytes);
        assert_eq!(node_id.into_bytes(), bytes);
    }

    #[test]
    fn position_converts_to_target() {
        let bytes = [0x7a; ID_LEN];
        let position = Position::from_bytes(bytes);
        let target: Target = position.into();

        assert_eq!(target.as_bytes(), &bytes);
        assert_eq!(position.distance_to(&target).leading_zeros(), 256);
    }

    #[test]
    fn hex_roundtrip() {
        let hex = "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401000000000000000000000001";
        let node_id: Position = hex.parse().unwrap();

        assert_eq!(node_id.to_string(), hex);
        assert_eq!(format!("{node_id:?}"), format!("Position({hex})"));

        let target: Target = hex.parse().unwrap();
        assert_eq!(target.to_string(), hex);

        let distance: Distance = hex.parse().unwrap();
        assert_eq!(distance.to_string(), hex);
    }

    #[test]
    fn invalid_hex_is_rejected() {
        assert!(matches!(
            Position::from_str("abc"),
            Err(ParseIdError::InvalidLength {
                expected: 64,
                got: 3
            })
        ));
        assert!(matches!(
            Position::from_str(&"z".repeat(64)),
            Err(ParseIdError::InvalidHex { index: 0, .. })
        ));
    }

    #[test]
    fn unicode_id_is_rejected_without_panicking() {
        assert!(Position::from_str("aéa").is_err());
    }

    #[test]
    fn plus_sign_is_not_a_hex_digit() {
        assert!(matches!(
            Position::from_str(&"+0".repeat(32)),
            Err(ParseIdError::InvalidHex {
                index: 0,
                byte: b'+'
            })
        ));
    }

    #[test]
    fn odd_number_of_characters_is_rejected() {
        assert!(matches!(
            Position::from_str("abc"),
            Err(ParseIdError::InvalidLength { .. })
        ));
    }

    #[test]
    fn postcard_encoding_is_raw_key_bytes() {
        let bytes = [0x5a; ID_LEN];

        assert_eq!(postcard::to_vec(&Target::from_bytes(bytes)).unwrap(), bytes);
        assert_eq!(
            postcard::to_vec(&Position::from_bytes(bytes)).unwrap(),
            bytes
        );

        let distance: Distance = "5a".repeat(ID_LEN).parse().unwrap();
        assert_eq!(postcard::to_vec(&distance).unwrap(), bytes);
    }
}
