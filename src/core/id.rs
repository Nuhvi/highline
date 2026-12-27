use std::fmt::{self, Debug, Display, Formatter};
use std::str::FromStr;

use iroh_base::EndpointId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const ID_LEN: usize = 32;

/// Shared 256-bit backing representation. Public wrappers give it meaning.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Bytes32([u8; ID_LEN]);

impl Serialize for Bytes32 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if serializer.is_human_readable() {
            let mut text = String::with_capacity(ID_LEN * 2);
            for byte in self.0 {
                use std::fmt::Write as _;
                write!(&mut text, "{byte:02x}").expect("writing to a string cannot fail");
            }
            serializer.serialize_str(&text)
        } else {
            self.0.serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for Bytes32 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        if deserializer.is_human_readable() {
            let text = String::deserialize(deserializer)?;
            parse_hex(&text).map(Self).map_err(serde::de::Error::custom)
        } else {
            <[u8; ID_LEN]>::deserialize(deserializer).map(Self)
        }
    }
}

impl Bytes32 {
    const ZERO: Self = Self([0; ID_LEN]);

    fn abs_diff(&self, other: &Self) -> Self {
        let (greater, lesser) = if self.0 >= other.0 {
            (&self.0, &other.0)
        } else {
            (&other.0, &self.0)
        };
        let mut out = [0u8; ID_LEN];
        let mut borrow = 0u16;
        for index in (0..ID_LEN).rev() {
            let lhs = u16::from(greater[index]);
            let rhs = u16::from(lesser[index]) + borrow;
            if lhs >= rhs {
                out[index] = (lhs - rhs) as u8;
                borrow = 0;
            } else {
                out[index] = (lhs + 256 - rhs) as u8;
                borrow = 1;
            }
        }
        Self(out)
    }

    /// Two's-complement negation modulo 2^256.
    fn wrapping_neg(&self) -> Self {
        let mut out = [0u8; ID_LEN];
        let mut carry = 1u16;
        for index in (0..ID_LEN).rev() {
            let sum = u16::from(!self.0[index]) + carry;
            out[index] = sum as u8;
            carry = sum >> 8;
        }
        Self(out)
    }

    fn ring_distance(&self, other: &Self) -> Self {
        let forward = self.abs_diff(other);
        if forward == Self::ZERO {
            return forward;
        }
        let backward = forward.wrapping_neg();
        if forward < backward {
            forward
        } else {
            backward
        }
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

/// A value in the 256-bit DHT keyspace: query targets, content hashes, and
/// the keyspace location of an [`EndpointId`] on the numeric ring.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Target(Bytes32);

/// Circular distance between two keyspace values on the numeric ring.
///
/// This is the length of the shorter numeric arc between the two IDs, so
/// smaller values are closer both clockwise and counterclockwise. Ordering is
/// lexicographic over the big-endian bytes.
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
        Distance(self.0.ring_distance(&other.0))
    }

    /// Construct a deterministic target in the ring-distance bucket `bucket`
    /// relative to `local`.
    ///
    /// `material` supplies the random-looking lower bits of the ring distance;
    /// `subtract` chooses which side of the ring to place the target on. The
    /// resulting target is always in the requested bucket.
    pub(crate) fn in_ring_bucket(
        local: &Self,
        bucket: u8,
        material: &[u8; ID_LEN],
        subtract: bool,
    ) -> Self {
        let local = *local.as_bytes();
        if bucket == 0 {
            let mut target = local;
            target[0] ^= 0x80;
            return Self::from_bytes(target);
        }

        let byte_index = usize::from(bucket / 8);
        let bit_index = bucket % 8;
        let mut distance = *material;
        distance[..byte_index].fill(0);
        let leading_bit = 1u8 << (7 - bit_index);
        distance[byte_index] = leading_bit | (distance[byte_index] & (leading_bit - 1));

        let target = if subtract {
            wrapping_sub(&local, &distance)
        } else {
            wrapping_add(&local, &distance)
        };
        Self::from_bytes(target)
    }
}

fn wrapping_add(left: &[u8; ID_LEN], right: &[u8; ID_LEN]) -> [u8; ID_LEN] {
    let mut out = [0u8; ID_LEN];
    let mut carry = 0u16;
    for index in (0..ID_LEN).rev() {
        let sum = u16::from(left[index]) + u16::from(right[index]) + carry;
        out[index] = sum as u8;
        carry = sum >> 8;
    }
    out
}

fn wrapping_sub(left: &[u8; ID_LEN], right: &[u8; ID_LEN]) -> [u8; ID_LEN] {
    let mut out = [0u8; ID_LEN];
    let mut borrow = 0i16;
    for index in (0..ID_LEN).rev() {
        let difference = i16::from(left[index]) - i16::from(right[index]) - borrow;
        if difference < 0 {
            out[index] = (difference + 256) as u8;
            borrow = 1;
        } else {
            out[index] = difference as u8;
            borrow = 0;
        }
    }
    out
}

impl From<EndpointId> for Target {
    fn from(id: EndpointId) -> Self {
        Self(Bytes32(*id.as_bytes()))
    }
}

impl Distance {
    /// Largest possible ring distance: half the ring (0x8000…0000).
    pub const MAX: Self = Self(Bytes32({
        let mut bytes = [0u8; ID_LEN];
        bytes[0] = 0x80;
        bytes
    }));

    pub const fn from_bytes(bytes: [u8; ID_LEN]) -> Self {
        Self(Bytes32(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0.0
    }

    pub const fn into_bytes(self) -> [u8; ID_LEN] {
        self.0.0
    }

    pub fn leading_zeros(&self) -> u16 {
        self.0.leading_zeros()
    }

    pub(crate) fn fraction(&self) -> f64 {
        let bytes = self.as_bytes();
        let mut top = 0u64;
        for byte in &bytes[..8] {
            top = (top << 8) | u64::from(*byte);
        }
        top as f64 / 2f64.powi(64)
    }

    pub(crate) fn from_fraction(fraction: f64) -> Self {
        let fraction = fraction.clamp(0.0, 0.5);
        let scaled = (fraction * 2f64.powi(64)).round() as u64;
        let mut bytes = [0u8; ID_LEN];
        bytes[..8].copy_from_slice(&scaled.to_be_bytes());
        if scaled == 0 && fraction > 0.0 {
            bytes[ID_LEN - 1] = 1;
        }
        Self::from_bytes(bytes)
    }

    /// Multiply this distance by a small factor, widening to 40 bytes so the
    /// product can be compared without overflow.
    pub(crate) fn mul_small(&self, factor: usize) -> [u8; 40] {
        let factor = factor as u64;
        let mut out = [0u8; 40];
        let mut carry = 0u128;
        for (index, byte) in self.as_bytes().iter().enumerate().rev() {
            let value = u128::from(*byte) * u128::from(factor) + carry;
            out[index + 8] = value as u8;
            carry = value >> 8;
        }
        for index in (0..8).rev() {
            out[index] = carry as u8;
            carry >>= 8;
        }
        debug_assert_eq!(carry, 0);
        out
    }

    /// Band index in `0..bands` for this distance relative to `window_radius`.
    pub(crate) fn band(&self, window_radius: &Self, bands: usize) -> usize {
        if bands <= 1 {
            return 0;
        }
        if window_radius.leading_zeros() == 256 {
            return 0;
        }
        if self >= window_radius {
            return bands - 1;
        }
        let scaled_distance = self.mul_small(bands);
        let mut low = 0usize;
        let mut high = bands;
        while low + 1 < high {
            let mid = low + (high - low) / 2;
            if scaled_distance >= window_radius.mul_small(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        low.min(bands - 1)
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
            got: bytes.chars().count(),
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

impl FromStr for Distance {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_hex(s).map(|bytes| Self(Bytes32(bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    #[test]
    fn ring_distance_orders_by_shorter_arc() {
        let zero = Target::ZERO;
        let opposite = Target::from_bytes({
            let mut bytes = [0u8; ID_LEN];
            bytes[0] = 0x80;
            bytes
        });
        let closest = Target::from_bytes([
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1,
        ]);
        let predecessor = Target::from_bytes([0xff; ID_LEN]);

        assert_eq!(zero.distance_to(&opposite), Distance::MAX);
        assert_eq!(zero.distance_to(&opposite).leading_zeros(), 0);
        assert_eq!(zero.distance_to(&closest).leading_zeros(), 255);
        assert_eq!(zero.distance_to(&predecessor).leading_zeros(), 255);
        assert_eq!(predecessor.distance_to(&zero).leading_zeros(), 255);
        assert!(zero.distance_to(&closest) < zero.distance_to(&opposite));
    }

    #[test]
    fn identical_values_have_zero_distance() {
        let target = Target::from_bytes([0x42; ID_LEN]);
        let distance = target.distance_to(&target);

        assert_eq!(distance.leading_zeros(), 256);
        assert_eq!(distance.as_bytes(), &[0u8; ID_LEN]);
    }

    #[test]
    fn ring_distance_is_numeric_not_xor() {
        let mut left_bytes = [0xff; ID_LEN];
        left_bytes[0] = 0x1f;
        let left = Target::from_bytes(left_bytes);

        let mut target_bytes = [0u8; ID_LEN];
        target_bytes[0] = 0x20;
        let target = Target::from_bytes(target_bytes);

        let mut right_bytes = [0u8; ID_LEN];
        right_bytes[0] = 0x20;
        right_bytes[ID_LEN - 1] = 1;
        let right = Target::from_bytes(right_bytes);

        assert_eq!(left.distance_to(&target).leading_zeros(), 255);
        assert_eq!(right.distance_to(&target).leading_zeros(), 255);
        assert_eq!(left.distance_to(&right).leading_zeros(), 254);
    }

    #[test]
    fn distance_to_furthest_is_max() {
        let zero = Target::ZERO;
        let opposite = Target::from_bytes({
            let mut bytes = [0u8; ID_LEN];
            bytes[0] = 0x80;
            bytes
        });
        let predecessor = Target::from_bytes([0xff; ID_LEN]);

        assert_eq!(zero.distance_to(&opposite), Distance::MAX);
        assert_eq!(zero.distance_to(&opposite).leading_zeros(), 0);
        assert_eq!(zero.distance_to(&predecessor).leading_zeros(), 255);
    }

    #[test]
    fn bytes_conversion_roundtrip() {
        let bytes = [0x5a; ID_LEN];
        let target = Target::from_bytes(bytes);
        assert_eq!(target.as_bytes(), &bytes);
        assert_eq!(target.into_bytes(), bytes);
    }

    #[test]
    fn endpoint_id_converts_to_target_without_hashing() {
        let id = SecretKey::from_bytes(&[0x7a; 32]).public();
        let target = Target::from(id);

        assert_eq!(target.as_bytes(), id.as_bytes());
        assert_eq!(Target::from(id).distance_to(&target).leading_zeros(), 256);
    }

    #[test]
    fn hex_roundtrip() {
        let hex = "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401000000000000000000000001";

        let target: Target = hex.parse().unwrap();
        assert_eq!(target.to_string(), hex);
        assert_eq!(format!("{target:?}"), format!("Target({hex})"));

        let distance: Distance = hex.parse().unwrap();
        assert_eq!(distance.to_string(), hex);
    }

    #[test]
    fn invalid_hex_is_rejected() {
        assert!(matches!(
            Target::from_str("abc"),
            Err(ParseIdError::InvalidLength {
                expected: 64,
                got: 3
            })
        ));
        assert!(matches!(
            Target::from_str(&"z".repeat(64)),
            Err(ParseIdError::InvalidHex { index: 0, .. })
        ));
    }

    #[test]
    fn unicode_id_is_rejected_without_panicking() {
        assert!(Target::from_str("aéa").is_err());
    }

    #[test]
    fn plus_sign_is_not_a_hex_digit() {
        assert!(matches!(
            Target::from_str(&"+0".repeat(32)),
            Err(ParseIdError::InvalidHex {
                index: 0,
                byte: b'+'
            })
        ));
    }

    #[test]
    fn odd_number_of_characters_is_rejected() {
        assert!(matches!(
            Target::from_str("abc"),
            Err(ParseIdError::InvalidLength { .. })
        ));
    }

    #[test]
    fn json_encoding_is_hex_string() {
        let hex = "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401000000000000000000000001";
        let target: Target = hex.parse().unwrap();
        let distance: Distance = hex.parse().unwrap();

        assert_eq!(
            serde_json::to_string(&target).unwrap(),
            format!("\"{hex}\"")
        );
        assert_eq!(
            serde_json::from_str::<Target>(&format!("\"{hex}\"")).unwrap(),
            target
        );
        assert_eq!(
            serde_json::to_string(&distance).unwrap(),
            format!("\"{hex}\"")
        );
        assert!(serde_json::from_str::<Target>("\"not-hex\"").is_err());
    }

    #[test]
    fn ring_bucket_targets_land_in_the_requested_bucket() {
        let local = Target::from_bytes([0x11; ID_LEN]);
        let material = [0xa7; ID_LEN];
        for bucket in 0..=u8::MAX {
            for subtract in [false, true] {
                let target = Target::in_ring_bucket(&local, bucket, &material, subtract);
                assert_eq!(
                    local.distance_to(&target).leading_zeros(),
                    u16::from(bucket),
                    "bucket {bucket}, subtract {subtract}"
                );
            }
        }
    }

    #[test]
    fn postcard_encoding_is_raw_key_bytes() {
        let bytes = [0x5a; ID_LEN];

        assert_eq!(postcard::to_vec(&Target::from_bytes(bytes)).unwrap(), bytes);

        let distance: Distance = "5a".repeat(ID_LEN).parse().unwrap();
        assert_eq!(postcard::to_vec(&distance).unwrap(), bytes);
    }
}
