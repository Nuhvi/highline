//! Deterministic jittered sampling inside ring ranges.

use super::id::{ID_LEN, Id};

/// Little-endian 64-bit limbs of a 256-bit value.
type Limbs = [u64; 4];

/// Ring range starting at some low endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    /// The full ring.
    Full,
    /// The interval `low..low + span`.
    Partial(Id),
}

/// Uniform sample from `low..low + span`, or the full ring when `span` is
/// `Span::Full`.
///
/// The offset from `low` is `floor(span * material / 2^256)`, where `span` is
/// `2^256` for the full ring and `material` is read as a big-endian integer.
pub(crate) fn sample_in_ring_range(low: &Id, span: Span, material: &[u8; ID_LEN]) -> Id {
    let offset = match span {
        Span::Full => Id::from_bytes(*material),
        Span::Partial(span) => {
            let span = bytes_to_limbs(span.as_bytes());
            let material = bytes_to_limbs(material);
            Id::from_bytes(limbs_to_bytes(mul_high(span, material)))
        }
    };
    *low + offset
}

/// One sample per equal-width stratum of the range, in stratum order.
///
/// `count == 0` yields no samples. When `span` is not divisible by `count`,
/// adjacent strata can both produce the offset at their shared boundary.
pub(crate) fn sample_strata(
    low: &Id,
    span: Span,
    count: usize,
    mut material: impl FnMut(usize) -> [u8; ID_LEN],
) -> impl Iterator<Item = Id> {
    let low = *low;
    (0..count).map(move |index| {
        // usize is at most 64 bits on supported targets, so these are lossless.
        let position = index as u64;
        let material = bytes_to_limbs(&material(index));
        // 320-bit numerator, split into its low 256 bits and top limb.
        let (lo, top) = match span {
            Span::Partial(span) => {
                let span = bytes_to_limbs(span.as_bytes());
                mul_add(span, position, mul_high(span, material))
            }
            Span::Full => (material, position),
        };
        low + Id::from_bytes(limbs_to_bytes(div(top, lo, count as u64)))
    })
}

fn bytes_to_limbs(bytes: &[u8; ID_LEN]) -> Limbs {
    let mut limbs = [0; 4];
    for (limb, chunk) in limbs.iter_mut().zip(bytes.rchunks_exact(8)) {
        *limb = u64::from_be_bytes(chunk.try_into().expect("a limb is 8 bytes"));
    }
    limbs
}

fn limbs_to_bytes(limbs: Limbs) -> [u8; ID_LEN] {
    let mut bytes = [0; ID_LEN];
    for (limb, chunk) in limbs.iter().zip(bytes.rchunks_exact_mut(8)) {
        chunk.copy_from_slice(&limb.to_be_bytes());
    }
    bytes
}

/// `value * factor + addend`, as (low 256 bits, top limb).
fn mul_add(value: Limbs, factor: u64, addend: Limbs) -> (Limbs, u64) {
    let mut low = [0; 4];
    let mut carry = 0u64;
    for i in 0..4 {
        // Cannot overflow: (2^64-1)^2 + 2 * (2^64-1) == 2^128-1.
        let t =
            u128::from(value[i]) * u128::from(factor) + u128::from(addend[i]) + u128::from(carry);
        low[i] = t as u64;
        carry = (t >> 64) as u64;
    }
    (low, carry)
}

/// `(top * 2^256 + low) / divisor`. Requires `top < divisor`, which makes the
/// quotient fit in 256 bits.
fn div(top: u64, low: Limbs, divisor: u64) -> Limbs {
    debug_assert!(top < divisor);
    let mut quotient = [0; 4];
    let mut remainder = top;
    for i in (0..4).rev() {
        let current = (u128::from(remainder) << 64) | u128::from(low[i]);
        quotient[i] = (current / u128::from(divisor)) as u64;
        remainder = (current % u128::from(divisor)) as u64;
    }
    quotient
}

/// High 256 bits of the 512-bit product of two 256-bit values.
fn mul_high(left: Limbs, right: Limbs) -> Limbs {
    let mut product = [0u64; 8];
    for i in 0..4 {
        let mut carry = 0u64;
        for j in 0..4 {
            let t = u128::from(left[i]) * u128::from(right[j])
                + u128::from(product[i + j])
                + u128::from(carry);
            product[i + j] = t as u64;
            carry = (t >> 64) as u64;
        }
        // Not yet written by any earlier row, so no further propagation.
        product[i + 4] = carry;
    }
    [product[4], product[5], product[6], product[7]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small(value: u64) -> Id {
        Id::from_bytes(limbs_to_bytes([value, 0, 0, 0]))
    }

    /// Independent u128 oracle: small spans, material with only its top limb set.
    #[test]
    fn matches_u128_oracle_including_stratum_edges() {
        for span in [0u64, 1, 3, 10, 1000, u32::MAX as u64] {
            for count in [1usize, 3, 4, 7, 8] {
                for top in [0u64, 1, 1 << 63, u64::MAX] {
                    let samples: Vec<_> =
                        sample_strata(&Id::ZERO, Span::Partial(small(span)), count, |_| {
                            limbs_to_bytes([0, 0, 0, top])
                        })
                        .collect();
                    assert_eq!(samples.len(), count);
                    for (index, sample) in samples.into_iter().enumerate() {
                        let position = ((index as u128) << 64) | u128::from(top);
                        let expected = u128::from(span) * position / ((count as u128) << 64);
                        assert_eq!(
                            sample,
                            small(expected as u64),
                            "span={span} count={count} index={index} top={top}"
                        );
                    }
                }
            }
        }
    }

    /// Exercises every carry path: MAX * (MAX + 1) == (MAX) * 2^256.
    #[test]
    fn maximal_inputs() {
        let max = [u64::MAX; 4];
        let mut expected = max;
        expected[0] -= 1;
        assert_eq!(mul_high(max, max), expected);
        assert_eq!(
            sample_in_ring_range(
                &Id::ZERO,
                Span::Partial(Id::from_bytes([0xff; ID_LEN])),
                &[0xff; ID_LEN]
            ),
            Id::from_bytes(limbs_to_bytes(expected))
        );
    }

    #[test]
    fn full_ring_offsets_cover_ring_strata() {
        let quarter = limbs_to_bytes([0, 0, 0, 1 << 62]);
        let materials = [[0; ID_LEN], [0; ID_LEN], [0; ID_LEN], [0xff; ID_LEN]];
        let samples: Vec<_> =
            sample_strata(&Id::ZERO, Span::Full, 4, |index| materials[index]).collect();
        assert_eq!(samples[0], Id::ZERO);
        assert_eq!(samples[1], Id::from_bytes(quarter));
        assert_eq!(samples[3], Id::from_bytes([0xff; ID_LEN]));
        assert_eq!(
            sample_in_ring_range(&Id::ZERO, Span::Full, &[0xa5; ID_LEN]),
            Id::from_bytes([0xa5; ID_LEN])
        );
    }

    #[test]
    fn zero_count_yields_no_samples() {
        let samples = sample_strata(&Id::ZERO, Span::Full, 0, |_| [0; ID_LEN]);
        assert_eq!(samples.count(), 0);
    }
}
