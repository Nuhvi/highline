//! Secure closest-node selection over an ID-sorted map.
//!
//! Candidates live in a `BTreeMap` keyed by ID, so the ring order around the
//! target can be walked outward with range seeks and the EDK/band boundaries
//! can be found without collecting and sorting every candidate first.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;

use super::Node;
use super::id::Id;

/// Largest secure prefix returned without distance stratification, relative to K.
pub(crate) const SECURE_RANGE_LIMIT_FACTOR: usize = 4;

/// Band index in `0..bands` for `distance` relative to `window_radius`.
///
/// Multiplication is widened to three limbs so large u128 distances do not
/// overflow while comparing `distance * bands` with `window_radius * mid`.
pub(crate) fn band(distance: u128, window_radius: u128, bands: usize) -> usize {
    if bands <= 1 || window_radius == 0 {
        return 0;
    }
    if distance >= window_radius {
        return bands - 1;
    }
    let scaled_distance = mul_small(distance, bands);
    let mut low = 0usize;
    let mut high = bands;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if scaled_distance >= mul_small(window_radius, mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low.min(bands - 1)
}

fn mul_small(value: u128, factor: usize) -> [u64; 3] {
    let factor = factor as u128;
    let low = u128::from(value as u64) * factor;
    let high = u128::from((value >> 64) as u64) * factor + (low >> 64);
    [(high >> 64) as u64, high as u64, low as u64]
}

/// Rank candidates in `candidates` relative to `target` and select from the
/// secure range, ignoring candidates for which `excluded` returns true.
///
/// The result is sorted by distance then ID, bounded by `4 * k`, and contains
/// at least `k` candidates when enough are available. The excluded predicate
/// must be pure: it may be called repeatedly, in different orders, and on
/// candidates already checked during an earlier pass.
pub(crate) fn select_secure_where(
    candidates: &BTreeMap<Id, Node>,
    target: &Id,
    k: usize,
    radius: u128,
    excluded: impl Fn(&Id) -> bool,
) -> Vec<(u128, Id)> {
    if k == 0 || candidates.is_empty() {
        return Vec::new();
    }

    let target = *target;
    let cap = k.saturating_mul(SECURE_RANGE_LIMIT_FACTOR);
    let excluded = &excluded;
    let ranked =
        move |low: u128| walk(candidates, target, low).filter(move |(_, id)| !excluded(id));

    let mut seen: Vec<(u128, Id)> = Vec::with_capacity(cap.min(candidates.len()).saturating_add(1));
    let mut nearest = ranked(0);
    while seen.len() <= cap {
        let Some(item) = nearest.next() else {
            return seen;
        };
        seen.push(item);
        if (k..=cap).contains(&seen.len()) && item.0 >= radius {
            return seen;
        }
    }

    // The secure range exceeds the resource cap. Keep the nearest K, then
    // stratify the rest across K equal-width bands over the secure range.
    seen.truncate(k);
    let boundary = ranked(radius).next();
    let window = boundary.map_or(radius, |(distance, _)| distance);
    debug_assert!(window > 0, "zero window returns before capping");
    debug_assert!(boundary.is_none_or(|(distance, _)| distance >= radius));

    // The last band stops at `window` and appends the one boundary candidate
    // separately, because the reference includes only the first node at or
    // beyond the radius, not every node tied with it.
    let mut bands: Vec<_> = (0..k)
        .map(|band_index| {
            let taken = seen
                .iter()
                .filter(|(distance, _)| band(*distance, window, k) == band_index)
                .count();
            let high = band_threshold(window, band_index + 1, k);
            let tail = if band_index + 1 == k { boundary } else { None };
            let stream = ranked(band_threshold(window, band_index, k))
                .take_while(move |&(distance, _)| distance < high)
                .chain(tail)
                .skip(taken)
                .peekable();
            (taken, stream)
        })
        .collect();

    while seen.len() < cap {
        let Some((rank, stream)) = bands
            .iter_mut()
            .filter_map(|(rank, stream)| {
                stream.peek()?;
                Some((rank, stream))
            })
            .min_by_key(|(rank, _)| **rank)
        else {
            break;
        };
        let item = stream.next().expect("selected band stream has a next item");
        *rank += 1;
        seen.push(item);
    }

    seen.sort_unstable();
    seen
}

/// Candidates in `(truncated distance, ID)` order, starting at distance `low`.
fn walk(map: &BTreeMap<Id, Node>, target: Id, low: u128) -> impl Iterator<Item = (u128, Id)> + '_ {
    let offset = id_from_high(low);

    // Clockwise owns distance 0 and the antipode.
    let from = id_add(target, offset);
    let cw = map
        .range(from..)
        .chain(map.range(..from))
        .map(move |(&id, _)| (id - target, id))
        .take_while(move |&(distance, _)| distance >= offset && distance <= HALF_RING);

    // Counterclockwise owns the open interval `(0, half)`.
    let from = target - offset;
    let ccw = map
        .range(..=from)
        .rev()
        .chain(map.range((Bound::Excluded(from), Bound::Unbounded)).rev())
        .map(move |(&id, _)| (target - id, id))
        .take_while(move |&(distance, _)| distance >= offset && distance < HALF_RING)
        .filter(|&(distance, _)| distance != Id::ZERO);

    let mut cw = cw.peekable();
    let mut ccw = ccw.peekable();
    let merged = std::iter::from_fn(move || {
        let take_ccw = match (cw.peek(), ccw.peek()) {
            (Some((cw_distance, _)), Some((ccw_distance, _))) => ccw_distance < cw_distance,
            (None, Some(_)) => true,
            _ => false,
        };
        if take_ccw { ccw.next() } else { cw.next() }
    })
    .map(|(distance, id)| (high_u128(distance), id));

    let mut merged = merged.peekable();
    let mut pending = VecDeque::new();
    std::iter::from_fn(move || {
        if let Some(item) = pending.pop_front() {
            return Some(item);
        }
        let first = merged.next()?;
        let layer = first.0;
        if merged.peek().is_none_or(|next| next.0 != layer) {
            return Some(first);
        }
        pending.push_back(first);
        while let Some(item) = merged.next_if(|item| item.0 == layer) {
            pending.push_back(item);
        }
        pending.make_contiguous().sort_unstable();
        pending.pop_front()
    })
}

/// Smallest distance mapped to `band_index` by `band(distance, window, k)`.
fn band_threshold(window: u128, band_index: usize, k: usize) -> u128 {
    debug_assert!(band_index <= k);
    let index = band_index as u128;
    let bands = k as u128;
    (window / bands) * index + ((window % bands) * index).div_ceil(bands)
}

const HALF_RING: Id = {
    let mut bytes = [0u8; 32];
    bytes[0] = 0x80;
    Id::from_bytes(bytes)
};

fn id_from_high(value: u128) -> Id {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(&value.to_be_bytes());
    Id::from_bytes(bytes)
}

fn high_u128(id: Id) -> u128 {
    u128::from_be_bytes(
        id.as_bytes()[..16]
            .try_into()
            .expect("Id has at least 16 bytes"),
    )
}

fn id_add(left: Id, right: Id) -> Id {
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut output = [0u8; 32];
    let mut carry = 0u16;
    for index in (0..32).rev() {
        let sum = u16::from(left[index]) + u16::from(right[index]) + carry;
        output[index] = sum as u8;
        carry = sum >> 8;
    }
    Id::from_bytes(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::distance::{MAX_DISTANCE, distance_from_fraction};
    use iroh_base::SecretKey;
    use std::time::Duration;

    const ID_ONE: Id = {
        let mut bytes = [0u8; 32];
        bytes[31] = 1;
        Id::from_bytes(bytes)
    };

    fn identity(seed: u8) -> Id {
        SecretKey::from_bytes(&[seed; 32]).public().into()
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 32
        }
    }

    fn mapped(ids: impl IntoIterator<Item = Id>) -> BTreeMap<Id, Node> {
        ids.into_iter()
            .map(|id| (id, Node::new(id, Duration::ZERO)))
            .collect()
    }

    fn select_secure(
        candidates: &BTreeMap<Id, Node>,
        target: &Id,
        k: usize,
        radius: u128,
    ) -> Vec<(u128, Id)> {
        select_secure_where(candidates, target, k, radius, |_| false)
    }

    fn reference(map: &BTreeMap<Id, Node>, target: &Id, k: usize, radius: u128) -> Vec<(u128, Id)> {
        reference_select(
            &map.keys()
                .map(|id| (id.distance_to(target), *id))
                .collect::<Vec<_>>(),
            k,
            radius,
        )
    }

    fn reference_select(candidates: &[(u128, Id)], k: usize, radius: u128) -> Vec<(u128, Id)> {
        if k == 0 {
            return Vec::new();
        }
        let mut sorted = candidates.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.is_empty() {
            return sorted;
        }
        let cap = k * 4;
        let boundary = sorted
            .iter()
            .position(|(distance, _)| *distance >= radius)
            .map_or(sorted.len(), |index| index + 1);
        let end = boundary.max(k.min(sorted.len()));
        if end <= cap {
            sorted.truncate(end);
            return sorted;
        }
        let window = radius.max(sorted[end - 1].0);
        let prefix = k.min(end);
        let mut counts = std::collections::BTreeMap::new();
        for &(distance, _) in &sorted[..prefix] {
            *counts.entry(band(distance, window, k)).or_insert(0usize) += 1;
        }
        let mut keyed: Vec<((usize, usize), (u128, Id))> = Vec::new();
        for &entry in &sorted[prefix..end] {
            let band = band(entry.0, window, k);
            let rank = *counts.entry(band).or_insert(0usize);
            *counts.get_mut(&band).unwrap() += 1;
            keyed.push(((rank, band), entry));
        }
        keyed.sort_unstable_by_key(|(key, _)| *key);
        let take = (cap - prefix).min(keyed.len());
        let mut out = sorted[..prefix].to_vec();
        out.extend(keyed.into_iter().take(take).map(|(_, entry)| entry));
        out.sort_unstable();
        out
    }

    fn low_offset(value: u128) -> Id {
        let mut bytes = [0u8; 32];
        bytes[16..].copy_from_slice(&value.to_be_bytes());
        Id::from_bytes(bytes)
    }

    fn filtered_map(map: &BTreeMap<Id, Node>, excluded: &[Id]) -> BTreeMap<Id, Node> {
        map.iter()
            .filter(|(id, _)| !excluded.contains(id))
            .map(|(id, node)| (*id, node.clone()))
            .collect()
    }

    #[test]
    fn handles_empty_and_zero_k() {
        let empty: BTreeMap<Id, Node> = BTreeMap::new();
        let target = identity(0);
        assert!(select_secure(&empty, &target, 3, MAX_DISTANCE).is_empty());
        let map = mapped([identity(1)]);
        assert!(select_secure(&map, &target, 0, MAX_DISTANCE).is_empty());
    }

    #[test]
    fn matches_reference_on_random_sets() {
        let mut rng = Lcg(0x1234_5678_9abc_def0);
        for trial in 0..250 {
            let k = 1 + (rng.next() as usize % 8);
            let count = (rng.next() as usize) % 160;
            let mut ids = Vec::with_capacity(count);
            for _ in 0..count {
                let seed = (rng.next() % 256) as u8;
                let id = identity(seed);
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let map = mapped(ids);
            let target = identity((rng.next() % 256) as u8);
            let radius = match trial % 7 {
                0 => MAX_DISTANCE,
                1 => distance_from_fraction(0.25),
                2 => distance_from_fraction(0.001),
                3 => 0,
                4 => 3,
                5 => distance_from_fraction(0.1),
                _ => u128::from(rng.next()) << 95,
            };
            assert_eq!(
                select_secure(&map, &target, k, radius),
                reference(&map, &target, k, radius),
                "mismatch on trial {trial} (count {count}, k {k}, radius {radius})"
            );
        }
    }

    #[test]
    fn matches_reference_with_exclusions() {
        let mut rng = Lcg(0xfeed_face_cafe_beef);
        for trial in 0..60 {
            let k = 1 + (rng.next() as usize % 6);
            let target = identity((rng.next() % 256) as u8);
            let mut ids = Vec::new();
            for _ in 0..80 {
                let id = identity((rng.next() % 256) as u8);
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let map = mapped(ids);
            let excluded: Vec<Id> = map
                .keys()
                .copied()
                .filter(|_| rng.next() % 5 == 0)
                .collect();
            let filtered: BTreeMap<Id, Node> = map
                .iter()
                .filter(|(id, _)| !excluded.contains(id))
                .map(|(id, node)| (*id, node.clone()))
                .collect();
            let radius = match trial % 4 {
                0 => MAX_DISTANCE,
                1 => distance_from_fraction(0.05),
                2 => 0,
                _ => distance_from_fraction(0.3),
            };
            assert_eq!(
                select_secure_where(&map, &target, k, radius, |id| excluded.contains(id)),
                reference(&filtered, &target, k, radius),
                "excluded mismatch on trial {trial}"
            );
        }
    }

    #[test]
    fn matches_reference_on_clustered_ties() {
        let mut rng = Lcg(7);
        for trial in 0..2000 {
            let k = 1 + (rng.next() as usize % 5);
            let target = identity(trial as u8);
            let map = mapped((0..60).map(|_| {
                let mut bytes = [0u8; 32];
                let high = u128::from(rng.next() % 24);
                bytes[..16].copy_from_slice(&high.to_be_bytes());
                bytes[31] = (rng.next() % 3) as u8;
                let offset = Id::from_bytes(bytes);
                if rng.next() & 1 == 0 {
                    id_add(target, offset)
                } else {
                    target - offset
                }
            }));
            let radius = u128::from(rng.next() % 30);
            assert_eq!(
                select_secure(&map, &target, k, radius),
                reference(&map, &target, k, radius),
                "trial={trial} k={k} radius={radius}"
            );
        }
    }

    #[test]
    fn handles_ties_wrap_and_antipode() {
        let target = Id::ZERO;
        let one = ID_ONE;
        let quarter = id_from_high(1u128 << 126);
        // Same truncated distance on both sides and around the wrap point.
        let mut ids = vec![
            target,
            id_add(target, quarter),
            target - quarter,
            target - one,
            id_add(one, one),
            HALF_RING,
            id_add(HALF_RING, one),
        ];
        ids.sort_unstable();
        let map = mapped(ids.clone());
        for radius in [
            0,
            1,
            distance_from_fraction(0.25),
            MAX_DISTANCE,
            MAX_DISTANCE + 1,
        ] {
            for k in 1..=5 {
                assert_eq!(
                    select_secure(&map, &target, k, radius),
                    reference(&map, &target, k, radius),
                    "k={k} radius={radius}"
                );
            }
        }

        // Distance layer collision from truncating the full 256-bit distance.
        let near = id_add(id_from_high(1u128 << 20), ID_ONE);
        let collision = [target, near, id_add(near, one), target - near];
        let collision_map = mapped(collision);
        assert_eq!(
            select_secure(&collision_map, &target, 2, MAX_DISTANCE),
            reference(&collision_map, &target, 2, MAX_DISTANCE)
        );
    }

    #[test]
    fn band_mapping_handles_scales_boundaries_and_tiny_values() {
        let zero = 0u128;
        let window = distance_from_fraction(0.25);
        let bands = 4;

        assert_eq!(band(zero, window, bands), 0);
        assert_eq!(band(distance_from_fraction(0.062499), window, bands), 0);
        assert_eq!(band(distance_from_fraction(0.0625), window, bands), 1);
        assert_eq!(band(distance_from_fraction(0.125), window, bands), 2);
        assert_eq!(band(window, window, bands), bands - 1);
        assert_eq!(band(window + 1, window, bands), bands - 1);

        // A zero window keeps only distance zero inside.
        assert_eq!(band(zero, zero, bands), 0);
        assert_eq!(band(1, zero, bands), 0);

        // The full 256-bit value distinguishes tiny bands when the window is tiny.
        let tiny_window = 10u128;
        assert_eq!(band(zero, tiny_window, bands), 0);
        assert_eq!(band(5, tiny_window, bands), 2);
        assert_eq!(band(10, tiny_window, bands), bands - 1);
        assert_eq!(band(11, tiny_window, bands), bands - 1);
        assert_eq!(band(5, tiny_window, 1), 0);
    }

    #[test]
    fn band_thresholds_match_band_mapping() {
        let mut rng = Lcg(0x00c0_ffee_1234_5678);
        for k in 1..=12 {
            for window in [
                0u128,
                1,
                2,
                k as u128,
                k as u128 + 1,
                17,
                MAX_DISTANCE,
                MAX_DISTANCE + 1,
                u128::MAX,
                distance_from_fraction(0.1),
            ] {
                let thresholds: Vec<u128> = (0..=k)
                    .map(|index| band_threshold(window, index, k))
                    .collect();
                assert_eq!(thresholds[0], 0);
                assert_eq!(thresholds[k], window);

                let mut distances = vec![
                    0,
                    window.saturating_sub(1),
                    window,
                    window.saturating_add(1),
                ];
                for &threshold in &thresholds {
                    distances.push(threshold.saturating_sub(1));
                    distances.push(threshold);
                    distances.push(threshold.saturating_add(1));
                }
                for _ in 0..32 {
                    distances.push(u128::from(rng.next()) << 95);
                }

                for distance in distances {
                    let expected = if k <= 1 || window == 0 {
                        0
                    } else if distance >= window {
                        k - 1
                    } else {
                        thresholds[1..k].partition_point(|&threshold| threshold <= distance)
                    };
                    assert_eq!(
                        band(distance, window, k),
                        expected,
                        "k={k} window={window} distance={distance}"
                    );
                }
            }
        }
    }

    #[test]
    fn handles_zero_distance_cluster_and_wrapped_layers() {
        for target in [ID_ONE, Id::from_bytes([0xff; 32]), Id::ZERO] {
            let mut ids = Vec::new();
            for delta in 0..30u128 {
                let offset = low_offset(delta);
                ids.push(id_add(target, offset));
                ids.push(target - offset);
            }
            // A non-zero distance so small windows can collide in thresholds.
            ids.push(id_add(target, id_from_high(1)));
            let map = mapped(ids);
            for radius in [0, 1, 2, MAX_DISTANCE, MAX_DISTANCE + 1, u128::MAX] {
                for k in 1..=5 {
                    assert_eq!(
                        select_secure(&map, &target, k, radius),
                        reference(&map, &target, k, radius),
                        "k={k} radius={radius} target={target}"
                    );
                }
            }
        }
    }

    #[test]
    fn handles_stratified_exclusions_and_empty_results() {
        let target = identity(9);
        let mut ids = Vec::new();
        for delta in 1..=20u128 {
            let offset = low_offset(delta);
            ids.push(id_add(target, offset));
            ids.push(target - offset);
        }
        for distance in 1..=5u128 {
            let offset = id_from_high(distance);
            ids.push(id_add(target, offset));
            ids.push(target - offset);
        }
        let map = mapped(ids);
        let mut ranked: Vec<(u128, Id)> = map
            .keys()
            .map(|id| (id.distance_to(&target), *id))
            .collect();
        ranked.sort_unstable();
        let distance_one = ranked
            .iter()
            .filter(|(distance, _)| *distance == 1)
            .map(|(_, id)| *id)
            .collect::<Vec<_>>();
        assert!(map.len() > 4 * 4);
        assert!(!distance_one.is_empty());

        let all_excluded: Vec<Id> = map.keys().copied().collect();
        let mut cases = vec![
            Vec::new(),
            vec![distance_one[0]],
            distance_one.clone(),
            all_excluded.clone(),
            all_excluded[..all_excluded.len() - 1].to_vec(),
            vec![ID_ONE, HALF_RING],
        ];
        cases.push(ranked[..7].iter().map(|(_, id)| *id).collect());

        for excluded in cases {
            let filtered = filtered_map(&map, &excluded);
            let expected = reference(&filtered, &target, 4, 1);
            let actual = select_secure_where(&map, &target, 4, 1, |id| excluded.contains(id));
            assert_eq!(actual, expected, "excluded={excluded:?}");
        }
        assert!(select_secure_where(&map, &target, 4, 1, |_| true).is_empty());
    }
}
