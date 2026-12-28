//! Secure closest-node selection over an ID-sorted map.
//!
//! Candidates live in a `BTreeMap` keyed by ID, so the ring order around the
//! target can be walked outward with range seeks and the EDK/band boundaries
//! can be found without collecting and sorting every candidate first.

use std::collections::BTreeMap;
use std::collections::btree_map::Range;
use std::ops::Bound;

use super::Node;
use super::distance::MAX_DISTANCE;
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
    let mut seen: Vec<(u128, Id)> = Vec::with_capacity(cap.min(candidates.len()).saturating_add(1));
    let mut cursor = RankedCursor::new(candidates, target, 0, max_distance_exclusive());
    let mut boundary_item: Option<(u128, Id)> = None;

    loop {
        if boundary_item.is_some() && seen.len() >= k {
            seen.truncate(k);
            return seen;
        }
        if seen.len() > cap {
            break;
        }

        let Some((distance, id)) = cursor.next_eligible(&excluded) else {
            return seen;
        };
        seen.push((distance, id));

        if boundary_item.is_none() && distance >= radius {
            boundary_item = Some((distance, id));
            if seen.len() >= k {
                if seen.len() <= cap {
                    return seen;
                }
                break;
            }
        }
    }

    // The secure range exceeds the resource cap. Keep the nearest K, then
    // stratify the rest across K equal-width bands over the secure range.
    let boundary = if boundary_item.is_some() {
        boundary_item
    } else {
        RankedCursor::new(candidates, target, radius, max_distance_exclusive())
            .next_eligible(&excluded)
    };
    debug_assert!(seen.len() >= k, "capped selection has at least K items");
    seen.truncate(k);
    let window_radius = boundary.map_or(radius, |(distance, _)| distance);
    debug_assert!(window_radius > 0, "zero window returns before capping");
    debug_assert!(boundary.is_none_or(|(distance, _)| distance >= radius));
    let border_key = boundary;

    let mut counts = vec![0usize; k];
    for &(distance, _) in &seen {
        counts[band(distance, window_radius, k)] += 1;
    }

    let thresholds: Vec<u128> = (0..=k)
        .map(|index| band_threshold(window_radius, index, k))
        .collect();

    // The last band stops at `window_radius` and appends the one boundary
    // candidate separately, because the reference includes only the first
    // node at or beyond the radius, not every node tied with it.
    let mut streams: Vec<BandStream<'_>> = (0..k)
        .map(|band_index| {
            let mut stream = BandStream {
                cursor: RankedCursor::new(
                    candidates,
                    target,
                    thresholds[band_index],
                    thresholds[band_index + 1],
                ),
                tail: if band_index + 1 == k {
                    border_key
                } else {
                    None
                },
                next: None,
                rank: counts[band_index],
                band: band_index,
            };
            stream.fill(&excluded);
            for _ in 0..counts[band_index] {
                let _ = stream.take(&excluded);
            }
            stream
        })
        .collect();

    while seen.len() < cap {
        let mut best: Option<(usize, (usize, usize, u128, Id))> = None;
        for (index, stream) in streams.iter().enumerate() {
            let Some((distance, id)) = stream.next else {
                continue;
            };
            let key = (stream.rank, stream.band, distance, id);
            if best.as_ref().is_none_or(|(_, best_key)| key < *best_key) {
                best = Some((index, key));
            }
        }
        let Some((index, _)) = best else {
            break;
        };
        let item = streams[index]
            .take(&excluded)
            .expect("selected band stream has a next item");
        streams[index].rank += 1;
        seen.push(item);
    }

    seen.sort_unstable();
    seen
}

/// Exclusive upper bound covering every possible truncated distance.
fn max_distance_exclusive() -> u128 {
    MAX_DISTANCE + 1
}

/// Smallest distance mapped to `band_index` by `band(distance, window, k)`.
fn band_threshold(window: u128, band_index: usize, k: usize) -> u128 {
    debug_assert!(band_index <= k);
    let index = band_index as u128;
    let bands = k as u128;
    (window / bands) * index + ((window % bands) * index).div_ceil(bands)
}

/// A lazy, distance-ordered stream of candidates within truncated distances
/// `[low, high)`.
struct BandStream<'a> {
    cursor: RankedCursor<'a>,
    tail: Option<(u128, Id)>,
    next: Option<(u128, Id)>,
    rank: usize,
    band: usize,
}

impl<'a> BandStream<'a> {
    fn fill(&mut self, excluded: &impl Fn(&Id) -> bool) {
        let from_cursor = self.cursor.next_eligible(excluded);
        // `tail` is the already-filtered boundary candidate for the last band.
        self.next = from_cursor.or_else(|| self.tail.take());
    }

    fn take(&mut self, excluded: &impl Fn(&Id) -> bool) -> Option<(u128, Id)> {
        let item = self.next.take();
        self.fill(excluded);
        item
    }
}

/// Walks candidates in `(truncated distance, ID)` order within `[low, high)`.
struct RankedCursor<'a> {
    map: &'a BTreeMap<Id, Node>,
    target: Id,
    low: u128,
    high: u128,
    current: Option<LayerCursor<'a>>,
}

impl<'a> RankedCursor<'a> {
    fn new(map: &'a BTreeMap<Id, Node>, target: Id, low: u128, high: u128) -> Self {
        Self {
            map,
            target,
            low,
            high,
            current: None,
        }
    }

    fn next_eligible(&mut self, excluded: &impl Fn(&Id) -> bool) -> Option<(u128, Id)> {
        loop {
            let (distance, id) = self.next_key()?;
            if !excluded(&id) {
                return Some((distance, id));
            }
        }
    }

    fn next_key(&mut self) -> Option<(u128, Id)> {
        if let Some(layer) = self.current.as_mut()
            && let Some(id) = layer.next_key(self.map)
        {
            return Some((layer.distance, id));
        }

        let start_distance = match self.current.as_ref() {
            Some(layer) => layer.distance.checked_add(1)?,
            None => self.low,
        };
        let distance = find_next_layer(self.map, self.target, start_distance, self.high)?;
        let mut layer =
            LayerCursor::new(self.target, distance).expect("found distance layer has ranges");
        let id = layer
            .next_key(self.map)
            .expect("found distance layer contains a key");
        self.current = Some(layer);
        Some((distance, id))
    }
}

const MAX_LAYER_RANGES: usize = 4;

#[derive(Clone, Copy)]
struct LinearRange {
    start: Id,
    end: Option<Id>,
}

/// Cached, sorted ID ranges and active range iterator for one distance layer.
struct LayerCursor<'a> {
    distance: u128,
    ranges: [LinearRange; MAX_LAYER_RANGES],
    range_count: usize,
    range_index: usize,
    range: Option<Range<'a, Id, Node>>,
}

impl<'a> LayerCursor<'a> {
    fn new(target: Id, distance: u128) -> Option<Self> {
        let (ranges, range_count) = layer_ranges(target, distance);
        if range_count == 0 {
            return None;
        }
        Some(Self {
            distance,
            ranges,
            range_count,
            range_index: 0,
            range: None,
        })
    }

    fn next_key(&mut self, map: &'a BTreeMap<Id, Node>) -> Option<Id> {
        loop {
            if let Some(range) = self.range.as_mut()
                && let Some((key, _)) = range.next()
            {
                return Some(*key);
            }
            self.range = None;
            if self.range_index >= self.range_count {
                return None;
            }
            let range = self.ranges[self.range_index];
            self.range_index += 1;
            let upper = match range.end {
                Some(end) => Bound::Excluded(end),
                None => Bound::Unbounded,
            };
            self.range = Some(map.range((Bound::Included(range.start), upper)));
        }
    }
}

/// Find the smallest truncated distance in `[minimum, high)` present in `map`.
fn find_next_layer(
    map: &BTreeMap<Id, Node>,
    target: Id,
    minimum: u128,
    high: u128,
) -> Option<u128> {
    if minimum > MAX_DISTANCE || minimum >= high {
        return None;
    }
    let lower_full = id_from_high(minimum);
    let upper_full = if high > MAX_DISTANCE {
        half_ring_plus_one()
    } else {
        id_from_high(high)
    };
    let full = nearest_full_distance(map, target, lower_full, upper_full)?;
    let distance = high_u128(full);
    (distance >= minimum && distance < high).then_some(distance)
}

/// Smallest full ring distance in `[minimum, maximum)` among map keys.
fn nearest_full_distance(
    map: &BTreeMap<Id, Node>,
    target: Id,
    minimum: Id,
    maximum: Id,
) -> Option<Id> {
    if minimum >= maximum {
        return None;
    }
    let half = HALF_RING;
    let one = ID_ONE;
    let mut best: Option<Id> = None;

    // Clockwise side owns distance 0 and the antipode; counterclockwise owns
    // the open interval `(0, half)` so no key is considered twice.
    let right_min = minimum;
    let right_max = maximum.min(half_ring_plus_one());
    if right_min <= half && right_min < right_max {
        let start = id_add(target, right_min);
        if let Some(key) = cyclic_successor(map, start) {
            let distance = key - target;
            if distance >= right_min && distance < right_max && distance <= half {
                best = Some(distance);
            }
        }
    }

    let left_min = minimum.max(one);
    let left_max = maximum.min(half);
    if left_min < left_max {
        let start = target - left_min;
        if let Some(key) = cyclic_predecessor(map, start) {
            let distance = target - key;
            if distance >= left_min
                && distance < left_max
                && best.is_none_or(|current| distance < current)
            {
                best = Some(distance);
            }
        }
    }

    best
}

/// Sorted linear ID ranges covering all IDs whose truncated distance equals
/// `distance`.
fn layer_ranges(target: Id, distance: u128) -> ([LinearRange; MAX_LAYER_RANGES], usize) {
    let mut ranges = [LinearRange {
        start: Id::ZERO,
        end: None,
    }; MAX_LAYER_RANGES];
    let mut count = 0;
    if distance > MAX_DISTANCE {
        return (ranges, count);
    }
    if distance == MAX_DISTANCE {
        let antipode = id_add(target, HALF_RING);
        push_cyclic_range(&mut ranges, &mut count, antipode, ID_ONE);
    } else {
        let low_full = id_from_high(distance);
        let high_full = id_from_high(distance + 1);

        // Clockwise arc: target + [low_full, high_full).
        let right_start = id_add(target, low_full);
        push_cyclic_range(&mut ranges, &mut count, right_start, high_full - low_full);

        // Counterclockwise arc: target - [low_full, high_full), excluding
        // target itself when distance == 0. Enumerated as the increasing ID
        // interval from target - (high_full - 1) up to target - left_min.
        let left_min = if distance == 0 { ID_ONE } else { low_full };
        let left_width = high_full - left_min;
        let left_start = target - (high_full - ID_ONE);
        push_cyclic_range(&mut ranges, &mut count, left_start, left_width);
    }

    for index in 1..count {
        let mut position = index;
        while position > 0 && ranges[position].start < ranges[position - 1].start {
            ranges.swap(position, position - 1);
            position -= 1;
        }
    }
    (ranges, count)
}

/// Add the cyclic half-open interval `[start, start + width)` to `ranges`.
fn push_cyclic_range(
    ranges: &mut [LinearRange; MAX_LAYER_RANGES],
    count: &mut usize,
    start: Id,
    width: Id,
) {
    if width == Id::ZERO {
        return;
    }
    let (end, overflow) = id_add_with_carry(start, width);
    if overflow {
        debug_assert!(*count < MAX_LAYER_RANGES);
        ranges[*count] = LinearRange { start, end: None };
        *count += 1;
        if end != Id::ZERO {
            debug_assert!(*count < MAX_LAYER_RANGES);
            ranges[*count] = LinearRange {
                start: Id::ZERO,
                end: Some(end),
            };
            *count += 1;
        }
    } else {
        debug_assert!(*count < MAX_LAYER_RANGES);
        ranges[*count] = LinearRange {
            start,
            end: Some(end),
        };
        *count += 1;
    }
}

fn cyclic_successor(map: &BTreeMap<Id, Node>, at: Id) -> Option<Id> {
    map.range(at..)
        .next()
        .map(|(key, _)| *key)
        .or_else(|| map.first_key_value().map(|(key, _)| *key))
}

fn cyclic_predecessor(map: &BTreeMap<Id, Node>, at: Id) -> Option<Id> {
    map.range(..=at)
        .next_back()
        .map(|(key, _)| *key)
        .or_else(|| map.last_key_value().map(|(key, _)| *key))
}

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

fn half_ring_plus_one() -> Id {
    id_add_with_carry(HALF_RING, ID_ONE).0
}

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
    id_add_with_carry(left, right).0
}

fn id_add_with_carry(left: Id, right: Id) -> (Id, bool) {
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut output = [0u8; 32];
    let mut carry = 0u16;
    for index in (0..32).rev() {
        let sum = u16::from(left[index]) + u16::from(right[index]) + carry;
        output[index] = sum as u8;
        carry = sum >> 8;
    }
    (Id::from_bytes(output), carry != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::distance::distance_from_fraction;
    use iroh_base::SecretKey;
    use std::time::Duration;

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
            self.0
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
                _ => rng.next() as u128,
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
            let k = 1 + (rng.next() >> 32) as usize % 5;
            let target = identity(trial as u8);
            let map = mapped((0..60).map(|_| {
                let mut bytes = [0u8; 32];
                let high = u128::from((rng.next() >> 32) % 24);
                bytes[..16].copy_from_slice(&high.to_be_bytes());
                bytes[31] = ((rng.next() >> 32) % 3) as u8;
                let offset = Id::from_bytes(bytes);
                if rng.next() >> 63 == 0 {
                    id_add(target, offset)
                } else {
                    target - offset
                }
            }));
            let radius = u128::from((rng.next() >> 32) % 30);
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
                    distances.push(rng.next() as u128);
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
