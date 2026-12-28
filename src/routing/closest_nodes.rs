//! Secure closest-node selection.
//!
//! A dense vertical cluster can sit closer to a target than every honest node.
//! Ranking by distance alone then returns only the cluster. We estimate the
//! expected distance of the K-th node from closest-node samples and keep
//! selecting past an abnormally dense cluster until that distance is reached.

use super::id::Id;


/// Largest secure prefix returned without distance stratification, relative to K.
const SECURE_RANGE_LIMIT_FACTOR: usize = 4;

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

/// Rank candidates by distance and select from the secure range.
///
/// Selection follows the secure range rule: include candidates in distance
/// order through the first one at or beyond the expected `k`-th distance
/// `radius`, but always at least `k` candidates. The result is bounded by `4k`.
///
/// If that secure range exceeds the cap, keep the nearest `k` candidates and
/// stratify the remaining slots across `k` equal-width distance bands over the
/// secure range. Each band's closest candidate is considered before any band's
/// second-closest, so a dense cluster near the target cannot consume the whole
/// result budget. Unused band slots are redistributed to denser bands. The
/// result is ordered by distance then endpoint ID and independent of input
/// order.
pub(crate) fn select_secure(
    candidates: impl IntoIterator<Item = (u128, Id)>,
    k: usize,
    radius: u128,
) -> Vec<(u128, Id)> {
    if k == 0 {
        return Vec::new();
    }
    let mut ranked: Vec<_> = candidates.into_iter().collect();
    ranked.sort_unstable();
    ranked.dedup();
    if ranked.is_empty() {
        return ranked;
    }

    let cap = k.saturating_mul(SECURE_RANGE_LIMIT_FACTOR);
    let boundary = ranked
        .iter()
        .position(|(distance, _)| *distance >= radius)
        .map_or(ranked.len(), |index| index + 1);
    let end = boundary.max(k.min(ranked.len()));
    if end <= cap {
        ranked.truncate(end);
        return ranked;
    }

    // The secure range is larger than the resource cap. Always keep the
    // nearest K, then fill the remaining slots by band rank over the secure
    // range so a dense cluster cannot take every slot.
    let window_radius = radius.max(ranked[end - 1].0);
    let prefix = k;
    let mut counts = vec![0usize; k];
    for (distance, _) in &ranked[..prefix] {
        counts[band(*distance, window_radius, k)] += 1;
    }

    let mut band_ranked = Vec::with_capacity(end - prefix);
    for &(distance, id) in &ranked[prefix..end] {
        let band = band(distance, window_radius, k);
        band_ranked.push((counts[band], band, (distance, id)));
        counts[band] += 1;
    }
    band_ranked.sort_unstable();
    let take = (cap - prefix).min(band_ranked.len());
    let mut output = Vec::with_capacity(prefix + take);
    output.extend_from_slice(&ranked[..prefix]);
    output.extend(
        band_ranked
            .into_iter()
            .take(take)
            .map(|(_, _, entry)| entry),
    );
    output.sort_unstable();
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::distance::{MAX_DISTANCE, distance_from_fraction};
    use crate::routing::id::Id;
    use iroh_base::SecretKey;

    fn identity(seed: u8) -> Id {
        SecretKey::from_bytes(&[seed; 32]).public().into()
    }

    fn sorted_distances(target: &Id, candidates: &[Id]) -> Vec<u128> {
        let mut distances: Vec<u128> = candidates
            .iter()
            .map(|id| Id::from(*id).distance_to(target))
            .collect();
        distances.sort_unstable();
        distances
    }

    fn entry(distance: f64, seed: u8) -> (u128, Id) {
        (distance_from_fraction(distance), identity(seed))
    }

    fn zero_distance() -> u128 {
        0
    }

    fn tiny_distance(last: u8) -> u128 {
        u128::from(last)
    }

    #[test]
    fn secure_selection_handles_empty_and_zero_k() {
        assert!(select_secure([], 3, MAX_DISTANCE).is_empty());
        assert!(
            select_secure(
                [(distance_from_fraction(0.1), identity(1))],
                0,
                MAX_DISTANCE
            )
            .is_empty()
        );
    }

    #[test]
    fn secure_selection_with_max_radius_returns_all_candidates() {
        let target = Id::ZERO;
        let candidates: Vec<_> = (0..5).rev().map(identity).collect();
        let distances = sorted_distances(&target, &candidates);
        let entries: Vec<_> = candidates
            .iter()
            .map(|id| (Id::from(*id).distance_to(&target), *id))
            .collect();
        let selected = select_secure(entries, 3, MAX_DISTANCE);
        assert_eq!(selected.len(), 5);
        assert_eq!(
            selected.iter().map(|entry| entry.0).collect::<Vec<_>>(),
            distances
        );
    }

    #[test]
    fn secure_selection_stops_at_the_first_node_at_or_beyond_the_radius() {
        let candidates = [
            entry(0.01, 1),
            entry(0.02, 2),
            entry(0.05, 3),
            entry(0.1, 4),
            entry(0.2, 5),
        ];
        // First candidate at or beyond the radius is included.
        let selected = select_secure(candidates.iter().copied(), 3, entry(0.1, 0).0);
        assert_eq!(selected, candidates[..4]);
        // Always keep at least k candidates even when the radius is tiny.
        let selected = select_secure(candidates.iter().copied(), 3, entry(0.001, 0).0);
        assert_eq!(selected, candidates[..3]);
        // A radius between nodes includes the first node past it.
        let selected = select_secure(candidates.iter().copied(), 1, entry(0.06, 0).0);
        assert_eq!(selected, candidates[..4]);
        // No candidate reaches the radius: the whole list is within range.
        let selected = select_secure(candidates.iter().copied(), 3, entry(0.5, 0).0);
        assert_eq!(selected, candidates);
    }

    #[test]
    fn secure_selection_overflow_keeps_prefix_and_spreads_bands() {
        let radius = distance_from_fraction(0.25);
        // 20 near Sybils fill the k prefix and the start of band 0.
        let mut candidates: Vec<_> = (0..20)
            .map(|index| entry(0.0001 + f64::from(index) * 0.0001, index as u8))
            .collect();
        // Two honest entries in each of bands 1..=3 inside the secure range.
        let honest = [
            (0.03125, 40),
            (0.04, 41),
            (0.09375, 42),
            (0.105, 43),
            (0.15625, 44),
            (0.17, 45),
            (0.21875, 46),
            (0.23, 47),
        ];
        for &(fraction, seed) in &honest {
            candidates.push(entry(fraction, seed));
        }

        let selected = select_secure(candidates.iter().copied(), 4, radius);
        assert_eq!(selected.len(), 16);
        assert!(selected.windows(2).all(|pair| pair[0] <= pair[1]));

        let mut ranked_sybils: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|(_, id)| (0..20).any(|seed| *id == identity(seed)))
            .collect();
        ranked_sybils.sort_unstable();
        assert_eq!(&selected[..4], &ranked_sybils[..4]);
        // Bands 1..=3 have no Sybils, so both closest entries in each are kept.
        for &(fraction, seed) in &honest[2..] {
            let expected = entry(fraction, seed);
            assert!(
                selected.contains(&expected),
                "expected band entry {expected:?} in {selected:?}"
            );
        }
        // Band 0's honest entries are beyond 20 closer Sybils and are masked.
        assert!(!selected.contains(&entry(honest[0].0, honest[0].1)));
        assert!(!selected.contains(&entry(honest[1].0, honest[1].1)));
    }

    #[test]
    fn secure_selection_redistributes_slots_when_bands_are_sparse() {
        let radius = distance_from_fraction(0.25);
        let mut candidates = Vec::new();
        for seed in 0..45 {
            candidates.push(entry(0.0001 + f64::from(seed) * 0.0002, seed));
        }
        candidates.push(entry(0.2, 200));
        let selected = select_secure(candidates, 10, radius);
        assert_eq!(selected.len(), 40);
        assert!(
            selected
                .iter()
                .any(|(distance, _)| *distance == distance_from_fraction(0.2))
        );
        assert!(
            selected
                .iter()
                .filter(|(distance, _)| *distance < distance_from_fraction(0.0125))
                .count()
                > 1,
            "leftover slots may go to the dense band"
        );
    }

    #[test]
    fn secure_selection_includes_the_boundary_and_keeps_ordering() {
        let boundary = select_secure(
            [entry(0.01, 1), entry(0.25, 2), entry(0.5, 3)],
            1,
            distance_from_fraction(0.25),
        );
        assert_eq!(boundary, vec![entry(0.01, 1), entry(0.25, 2)]);

        let fallback = select_secure(
            [entry(0.01, 1), entry(0.2, 2), entry(0.3, 3)],
            1,
            distance_from_fraction(0.02),
        );
        assert_eq!(fallback, vec![entry(0.01, 1), entry(0.2, 2)]);
    }

    #[test]
    fn band_mapping_handles_scales_boundaries_and_tiny_values() {
        let zero = zero_distance();
        let window = distance_from_fraction(0.25);
        let bands = 4;

        assert_eq!(band(zero, window, bands), 0);
        assert_eq!(band(distance_from_fraction(0.062499), window, bands), 0);
        assert_eq!(band(distance_from_fraction(0.0625), window, bands), 1);
        assert_eq!(band(distance_from_fraction(0.125), window, bands), 2);
        assert_eq!(band(window, window, bands), bands - 1);
        let above_window = window + 1;
        assert_eq!(band(above_window, window, bands), bands - 1);

        // A zero window keeps only distance zero inside.
        assert_eq!(band(zero, zero, bands), 0);
        assert_eq!(band(tiny_distance(1), zero, bands), 0);

        // The full 256-bit value distinguishes tiny bands when the window is tiny.
        let tiny_window = tiny_distance(10);
        assert_eq!(band(zero, tiny_window, bands), 0);
        assert_eq!(band(tiny_distance(5), tiny_window, bands), 2);
        assert_eq!(band(tiny_distance(10), tiny_window, bands), bands - 1);
        assert_eq!(band(tiny_distance(11), tiny_window, bands), bands - 1);
        assert_eq!(band(tiny_distance(5), tiny_window, 1), 0);
    }

    #[test]
    fn secure_selection_is_order_and_duplicate_independent() {
        let radius = distance_from_fraction(0.1);
        let mut candidates: Vec<_> = (0..14)
            .map(|index| entry(0.005 + f64::from(index) * 0.006, index))
            .collect();
        candidates.push(entry(0.005, 0));
        candidates.push(entry(0.1, 99));
        let expected = select_secure(candidates.iter().copied(), 2, radius);
        let mut reversed = candidates.clone();
        reversed.reverse();
        reversed.extend(candidates.iter().step_by(2).copied());
        assert_eq!(select_secure(reversed, 2, radius), expected);
        assert!(expected.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(expected.len() <= 8);
    }

    fn reference_select(
        candidates: &[(u128, Id)],
        k: usize,
        radius: u128,
    ) -> Vec<(u128, Id)> {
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

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }
    }

    #[test]
    fn secure_selection_matches_reference_and_is_mergeable() {
        let mut rng = Lcg(0x1234_5678_9abc_def0);
        for trial in 0..30 {
            let k = 1 + (rng.next() as usize % 8);
            let count = (rng.next() as usize) % 160;
            let mut candidates = Vec::with_capacity(count + 4);
            for _ in 0..count {
                let seed = (rng.next() % 256) as u8;
                let fraction = (rng.next() >> 11) as f64 / (1u64 << 53) as f64 * 0.5;
                candidates.push((distance_from_fraction(fraction), identity(seed)));
            }
            if let Some(first) = candidates.first().copied() {
                candidates.push(first);
                candidates.push(first);
            }
            let radius = match trial % 6 {
                0 => MAX_DISTANCE,
                1 => distance_from_fraction(0.25),
                2 => distance_from_fraction(0.001),
                3 => zero_distance(),
                4 => tiny_distance(3),
                _ => distance_from_fraction(0.1),
            };
            let expected = reference_select(&candidates, k, radius);
            assert_eq!(
                select_secure(candidates.iter().copied(), k, radius),
                expected,
                "reference mismatch on trial {trial}"
            );

            let mut noisy = candidates.clone();
            noisy.extend(candidates.iter().step_by(7).take(5).copied());
            noisy.reverse();
            assert_eq!(
                select_secure(noisy, k, radius),
                expected,
                "order/duplicate mismatch on trial {trial}"
            );

            let mut with_selected = candidates.clone();
            with_selected.extend(expected.iter().copied());
            assert_eq!(
                select_secure(with_selected, k, radius),
                expected,
                "duplicate-selection mismatch on trial {trial}"
            );
        }
    }
}
