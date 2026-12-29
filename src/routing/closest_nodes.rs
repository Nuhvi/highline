//! Secure closest-node selection over an ID-sorted map.
//!
//! Instead of taking nodes in distance order from the target, selection probes
//! `K` nonce-jittered IDs spread across the secure range `target ± radius` and
//! takes the closest not-yet-selected candidate to each probe. This samples
//! candidates across the whole secure range rather than following a dense
//! cluster around the target.

use std::collections::{BTreeMap, BTreeSet};

use super::Node;
use super::distance::{MAX_DISTANCE, distance_prefix};
use super::id::{ID_LEN, Id};
use super::sampling;

/// Local nonce for selection probes.
///
/// Held static for now; callers will supply a per-selection nonce later.
const SELECTION_NONCE: u64 = 0;

/// Rank candidates in `candidates` relative to `target` and select up to `k`
/// candidates, ignoring candidates for which `excluded` returns true.
///
/// Probes are distributed across the secure range `target ± radius`: the range
/// is split into `k` equal-width cells, and one probe ID is placed uniformly at
/// random (jittered by the selection nonce) inside each cell. For each probe,
/// the closest not-yet-seen eligible candidate is selected, nudged inward
/// toward the target rather than outward past the probe. Selection is not
/// clipped to the radius: a candidate just outside the range may win an outer
/// probe, preferring to extend the range over falling back toward the target.
/// The result is sorted by distance to `target` then ID.
///
/// The excluded predicate must be pure: it may be called repeatedly, in
/// different orders, and on candidates already checked during an earlier probe.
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
    let mut seen = BTreeSet::new();
    let mut selected = Vec::with_capacity(k.min(candidates.len()));

    for probe in probe_ids(&target, radius, k, SELECTION_NONCE) {
        let Some(id) = closest_unseen(candidates, &probe, &target, &seen, &excluded) else {
            break;
        };
        seen.insert(id);
        selected.push((id.distance_to(&target), id));
    }

    selected.sort_unstable();
    selected
}

/// Closest eligible candidate to `probe` that has not been selected yet.
///
/// Candidate distance to the probe is biased so that moving outward from the
/// probe (farther from the target than the probe is) costs extra, while moving
/// inward toward the target does not.
fn closest_unseen(
    candidates: &BTreeMap<Id, Node>,
    probe: &Id,
    target: &Id,
    seen: &BTreeSet<Id>,
    excluded: &impl Fn(&Id) -> bool,
) -> Option<Id> {
    let probe_distance = probe.distance_to(target);
    candidates
        .keys()
        .copied()
        .filter(|id| !seen.contains(id) && !excluded(id))
        .min_by_key(|id| {
            let to_probe = id.ring_distance_to(probe);
            let to_target = id.ring_distance_to(target);
            let distance_to_probe = distance_prefix(&to_probe);
            let distance_to_target = distance_prefix(&to_target);
            let outward = distance_to_target.saturating_sub(probe_distance);
            let score = distance_to_probe.saturating_add(outward);
            (score, to_probe, to_target, *id)
        })
}

/// `k` deterministic probe IDs in `[target - radius, target + radius]`.
///
/// The range is split into `k` equal-width cells, and each probe is placed
/// uniformly inside its cell using the nonce-derived material. For a full-ring
/// radius (`>= MAX_DISTANCE`) the cells cover the whole ring.
fn probe_ids(target: &Id, radius: u128, k: usize, nonce: u64) -> Vec<Id> {
    if k == 0 {
        return Vec::new();
    }
    let offset = Id::offset(radius.min(MAX_DISTANCE));
    let low = *target - offset;
    // The interval width is `2 * radius` on the 256-bit ring. Since
    // `radius < MAX_DISTANCE`, doubling the high-128-bit offset cannot wrap.
    let span = if radius >= MAX_DISTANCE {
        sampling::Span::Full
    } else {
        sampling::Span::Partial(offset + offset)
    };

    sampling::sample_strata(&low, span, k, |index| probe_material(target, index, nonce)).collect()
}

fn probe_material(target: &Id, index: usize, nonce: u64) -> [u8; ID_LEN] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"highline secure selection");
    hasher.update(&nonce.to_le_bytes());
    hasher.update(target.as_bytes());
    hasher.update(&(index as u64).to_le_bytes());
    *hasher.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::distance::distance_from_fraction;
    use iroh_base::SecretKey;
    use std::time::Duration;

    const ID_ONE: Id = {
        let mut bytes = [0u8; 32];
        bytes[31] = 1;
        Id::from_bytes(bytes)
    };

    const HALF_RING: Id = {
        let mut bytes = [0u8; 32];
        bytes[0] = 0x80;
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

    fn reference(
        map: &BTreeMap<Id, Node>,
        target: &Id,
        k: usize,
        radius: u128,
        excluded: impl Fn(&Id) -> bool,
    ) -> Vec<(u128, Id)> {
        if k == 0 || map.is_empty() {
            return Vec::new();
        }
        let mut seen = BTreeSet::new();
        let mut selected = Vec::new();
        for probe in probe_ids(target, radius, k, SELECTION_NONCE) {
            let probe_distance = probe.distance_to(target);
            let candidate = map
                .keys()
                .copied()
                .filter(|id| !seen.contains(id) && !excluded(id))
                .min_by_key(|id| {
                    let to_probe = id.ring_distance_to(&probe);
                    let to_target = id.ring_distance_to(target);
                    let distance_to_probe = distance_prefix(&to_probe);
                    let distance_to_target = distance_prefix(&to_target);
                    let outward = distance_to_target.saturating_sub(probe_distance);
                    let score = distance_to_probe.saturating_add(outward);
                    (score, to_probe, to_target, *id)
                });
            if let Some(id) = candidate {
                seen.insert(id);
                selected.push((id.distance_to(target), id));
            } else {
                break;
            }
        }
        selected.sort_unstable();
        selected
    }

    fn low_offset(value: u128) -> Id {
        let mut bytes = [0u8; 32];
        bytes[16..].copy_from_slice(&value.to_be_bytes());
        Id::from_bytes(bytes)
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
    fn probes_lie_inside_the_secure_range() {
        let target = identity(0x42);
        for radius in [
            0,
            1,
            3,
            distance_from_fraction(0.001),
            distance_from_fraction(0.1),
            distance_from_fraction(0.25),
            MAX_DISTANCE - 1,
            MAX_DISTANCE,
        ] {
            for k in [1, 2, 5, 8] {
                let probes = probe_ids(&target, radius, k, SELECTION_NONCE);
                assert_eq!(probes.len(), k);
                for probe in probes {
                    assert!(
                        probe.distance_to(&target) <= radius,
                        "probe outside radius={radius} k={k}"
                    );
                }
            }
        }
    }

    #[test]
    fn matches_reference_with_exclusions() {
        let mut rng = Lcg(0xfeed_face_cafe_beef);
        for trial in 0..80 {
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
            let radius = match trial % 5 {
                0 => MAX_DISTANCE,
                1 => distance_from_fraction(0.05),
                2 => 0,
                3 => distance_from_fraction(0.3),
                _ => distance_from_fraction(0.5),
            };
            assert_eq!(
                select_secure_where(&map, &target, k, radius, |id| excluded.contains(id)),
                reference(&map, &target, k, radius, |id| excluded.contains(id)),
                "excluded mismatch on trial {trial}"
            );
        }
    }

    #[test]
    fn returns_unique_k_candidates_and_filters_excluded() {
        let target = identity(9);
        let mut ids = Vec::new();
        for delta in 1..=20u128 {
            let offset = low_offset(delta);
            ids.push(target + offset);
            ids.push(target - offset);
        }
        let map = mapped(ids);
        let excluded: Vec<Id> = map.keys().copied().step_by(3).collect();
        let selected =
            select_secure_where(&map, &target, 8, MAX_DISTANCE, |id| excluded.contains(id));
        assert_eq!(selected.len(), 8);
        let unique: BTreeSet<Id> = selected.iter().map(|(_, id)| *id).collect();
        assert_eq!(unique.len(), selected.len());
        assert!(selected.iter().all(|(_, id)| !excluded.contains(id)));
        assert!(selected.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn handles_fewer_candidates_than_k_and_all_excluded() {
        let target = identity(9);
        let map = mapped((1..=3).map(|delta| target + low_offset(delta)));
        assert_eq!(select_secure(&map, &target, 8, MAX_DISTANCE).len(), 3);
        assert!(select_secure_where(&map, &target, 8, MAX_DISTANCE, |_| true).is_empty());
    }

    #[test]
    fn closest_unseen_tie_breaks_by_full_ring_distance() {
        let target = Id::ZERO;
        let probe = Id::ZERO;
        let map = mapped([target + low_offset(5), target + low_offset(1)]);
        let seen = BTreeSet::new();
        let chosen = closest_unseen(&map, &probe, &target, &seen, &|_| false);
        assert_eq!(chosen, Some(target + low_offset(1)));
    }

    #[test]
    fn handles_ties_wrap_and_antipode() {
        let target = Id::ZERO;
        let quarter = Id::offset(1u128 << 126);
        let mut ids = vec![
            target,
            target + quarter,
            target - quarter,
            target - ID_ONE,
            ID_ONE + ID_ONE,
            HALF_RING,
            HALF_RING + ID_ONE,
        ];
        ids.sort_unstable();
        let map = mapped(ids);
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
                    reference(&map, &target, k, radius, |_| false),
                    "k={k} radius={radius}"
                );
            }
        }
    }
}
