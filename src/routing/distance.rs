//! Ring distance computation and numeric distance conversions.

use super::id::{ID_LEN, Id};

/// Largest possible ring distance in the `u128` distance representation.
///
/// The 256-bit ring has a maximum distance of half the ring (`2^255`). Keeping
/// the leading 128 bits scales that to `2^127`.
pub(crate) const MAX_DISTANCE: u128 = 1u128 << 127;

/// Circular numeric distance on the 256-bit ring, represented by the leading
/// 128 bits of the full-width distance.
pub(crate) fn distance_to(left: &Id, right: &Id) -> u128 {
    distance_prefix(&left.ring_distance_to(right))
}

/// Leading 128 bits of a full-width ring distance.
pub(crate) fn distance_prefix(distance: &Id) -> u128 {
    u128::from_be_bytes(
        distance.as_bytes()[..ID_LEN / 2]
            .try_into()
            .expect("an ID is at least 16 bytes"),
    )
}

/// Convert a distance to the fraction of the full 256-bit keyspace it covers.
///
/// Ring distances occupy at most half the keyspace, so this is in `[0, 0.5]`.
pub(crate) fn distance_fraction(distance: u128) -> f64 {
    distance as f64 / u128::MAX as f64
}

/// Convert a fraction of the full 256-bit keyspace back to a `u128` distance.
///
/// Values are clamped to the valid half-ring range.
pub(crate) fn distance_from_fraction(fraction: f64) -> u128 {
    let fraction = fraction.clamp(0.0, 0.5);
    let scaled = (fraction * u128::MAX as f64).round();
    if scaled >= MAX_DISTANCE as f64 {
        return MAX_DISTANCE;
    }
    let scaled = scaled as u128;
    if scaled == 0 && fraction > 0.0 {
        1
    } else {
        scaled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::id::ID_LEN;

    #[test]
    fn ring_distance_orders_by_shorter_arc() {
        let zero = Id::ZERO;
        let mut opposite_bytes = [0u8; ID_LEN];
        opposite_bytes[0] = 0x80;
        let opposite = Id::from_bytes(opposite_bytes);
        let predecessor = Id::from_bytes([0xff; ID_LEN]);

        assert_eq!(distance_to(&zero, &opposite), MAX_DISTANCE);
        assert_eq!(zero.ring_distance_to(&opposite), opposite);
        assert_eq!(distance_to(&zero, &predecessor), 0);
        assert!(distance_to(&zero, &predecessor) < distance_to(&zero, &opposite));
    }

    #[test]
    fn identical_values_have_zero_distance() {
        let target = Id::from_bytes([0x42; ID_LEN]);
        assert_eq!(distance_to(&target, &target), 0);
        assert_eq!(target.ring_distance_to(&target), Id::ZERO);
    }

    #[test]
    fn distance_offsets_roundtrip_through_ring_distance() {
        let target = Id::from_bytes([0x42; ID_LEN]);
        for distance in [
            0,
            1,
            3,
            distance_from_fraction(0.001),
            distance_from_fraction(0.1),
            distance_from_fraction(0.25),
            MAX_DISTANCE - 1,
            MAX_DISTANCE,
        ] {
            let offset = Id::offset(distance);
            assert_eq!(distance_to(&(target + offset), &target), distance);
        }
    }
}
