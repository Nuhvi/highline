//! DHT size estimation and secure closest-node selection.
//!
//! A dense vertical cluster can sit closer to a target than every honest node.
//! Ranking by distance alone then returns only the cluster. We estimate the
//! expected distance of the K-th node from closest-node samples and keep
//! selecting past an abnormally dense cluster until that distance is reached.

use std::collections::VecDeque;

use iroh_base::EndpointId;
use serde::{Deserialize, Serialize};

use super::id::{Distance, Target};

/// Maximum number of recent samples retained by the estimator.
const SAMPLE_WINDOW: usize = 32;
/// Largest secure prefix returned without distance stratification, relative to K.
const SECURE_RANGE_LIMIT_FACTOR: usize = 4;
/// Require observations from more than one target before trusting the estimate.
const MIN_DISTINCT_TARGETS: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct EstimateSample {
    target: Target,
    radius: Distance,
}

/// Conservative rolling estimator of the expected K-th closest distance.
///
/// Localized vertical attacks make the closest distances very small, which
/// makes a per-query size estimate much too large. Keeping the largest recent
/// expected-distance sample means such poisoned samples cannot shrink the
/// selection radius.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DhtSizeEstimator {
    samples: VecDeque<EstimateSample>,
}

impl DhtSizeEstimator {
    pub(crate) fn observe(&mut self, target: Target, distances: &[Distance], k: usize) {
        let count = distances.len();
        if count == 0 || k == 0 {
            return;
        }
        let mut weighted = 0.0;
        for (index, distance) in distances.iter().enumerate() {
            weighted += (index + 1) as f64 * distance_fraction(distance);
        }
        // For m samples, the least-squares estimate of N + 1 is
        // C * keyspace / sum(i * d_i), so E[D_k] = k * sum(i * d_i) / C.
        let count_u = count as f64;
        let order_constant = count_u * (count_u + 1.0) * (2.0 * count_u + 1.0) / 6.0;
        let radius = k as f64 * weighted / order_constant;
        if !radius.is_finite() || radius <= 0.0 {
            return;
        }
        self.samples.push_back(EstimateSample {
            target,
            radius: distance_from_fraction(radius),
        });
        if self.samples.len() > SAMPLE_WINDOW {
            self.samples.pop_front();
        }
    }

    pub(crate) fn secure_radius(&self) -> Option<Distance> {
        // Hot path: this is consulted on every query pump and FindNode
        // response. The rolling window is tiny, so scan it without allocating.
        let mut first_target = None;
        let mut distinct_targets = 1usize;
        let mut radius = None;
        for sample in &self.samples {
            match first_target {
                None => first_target = Some(sample.target),
                Some(first)
                    if first != sample.target && distinct_targets < MIN_DISTINCT_TARGETS =>
                {
                    distinct_targets += 1;
                }
                _ => {}
            }
            radius = Some(match radius {
                Some(current) if current >= sample.radius => current,
                _ => sample.radius,
            });
        }
        (distinct_targets >= MIN_DISTINCT_TARGETS)
            .then_some(radius)
            .flatten()
    }

    /// Conservative DHT size consistent with the trusted secure radius.
    ///
    /// Ring distance counts nodes on both sides of the target, so the expected
    /// K-th ring distance is `k / (2 * (N + 1))` of the keyspace.
    pub(crate) fn dht_size_estimate(&self, k: usize) -> Option<f64> {
        if k == 0 {
            return None;
        }
        let radius = self.secure_radius()?;
        let fraction = distance_fraction(&radius);
        if !fraction.is_finite() || fraction <= 0.0 {
            return None;
        }
        let estimate = k as f64 / (2.0 * fraction) - 1.0;
        estimate.is_finite().then_some(estimate.max(1.0))
    }
}

/// Select nodes from the secure range in distance order.
///
/// The secure range ends at the first node at or beyond `radius`, or at the
/// end of the ranked list if no such node exists. Normally the whole range is
/// returned. If it exceeds the resource cap, return the cap in deterministic
/// distance order stratified across the whole range, including its boundary,
/// so a dense cluster cannot consume the entire result budget.
pub(crate) fn take_until_secure(
    ranked: &[(Distance, EndpointId)],
    k: usize,
    radius: Option<Distance>,
) -> Vec<(Distance, EndpointId)> {
    if k == 0 || ranked.is_empty() {
        return Vec::new();
    }
    let Some(radius) = radius else {
        return ranked.iter().take(k).copied().collect();
    };
    let boundary = ranked
        .iter()
        .position(|(distance, _)| *distance >= radius)
        .map_or(ranked.len(), |index| index + 1);
    let end = boundary.max(k.min(ranked.len()));
    let cap = k
        .saturating_mul(SECURE_RANGE_LIMIT_FACTOR)
        .min(ranked.len());
    if end <= cap {
        return ranked[..end].to_vec();
    }
    (0..cap)
        .map(|slot| ranked[slot * (end - 1) / (cap - 1)])
        .collect()
}

fn distance_fraction(distance: &Distance) -> f64 {
    let bytes = distance.as_bytes();
    let mut top = 0u64;
    for byte in &bytes[..8] {
        top = (top << 8) | u64::from(*byte);
    }
    top as f64 / 2f64.powi(64)
}

fn distance_from_fraction(fraction: f64) -> Distance {
    let fraction = fraction.clamp(0.0, 0.5);
    let scaled = (fraction * 2f64.powi(64)).round() as u64;
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(&scaled.to_be_bytes());
    if scaled == 0 && fraction > 0.0 {
        bytes[31] = 1;
    }
    Distance::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    fn distance(byte: u8) -> Distance {
        let mut bytes = [0u8; 32];
        bytes[0] = byte;
        Distance::from_bytes(bytes)
    }

    fn identity(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
    }

    #[test]
    fn estimator_ignores_a_later_poisoned_cluster() {
        let mut estimator = DhtSizeEstimator::default();
        let target_a = Target::from_bytes([0xaa; 32]);
        let target_b = Target::from_bytes([0xbb; 32]);
        estimator.observe(
            target_a,
            &[distance(0x10), distance(0x20), distance(0x30)],
            3,
        );
        assert_eq!(estimator.secure_radius(), None);
        estimator.observe(
            target_b,
            &[distance(0x10), distance(0x20), distance(0x30)],
            3,
        );
        let before = estimator.secure_radius().unwrap();
        estimator.observe(
            Target::from_bytes([0xcc; 32]),
            &[distance(1), distance(2), distance(3)],
            3,
        );
        assert_eq!(estimator.secure_radius().unwrap(), before);
    }

    #[test]
    fn estimator_reports_dht_size_from_secure_radius() {
        let mut estimator = DhtSizeEstimator::default();
        let target_a = Target::from_bytes([0xaa; 32]);
        let target_b = Target::from_bytes([0xbb; 32]);
        let distances = [
            distance_from_fraction(0.025),
            distance_from_fraction(0.05),
            distance_from_fraction(0.075),
        ];
        estimator.observe(target_a, &distances, 3);
        assert_eq!(estimator.dht_size_estimate(3), None);
        estimator.observe(target_b, &distances, 3);
        let estimate = estimator.dht_size_estimate(3).unwrap();
        assert!((estimate - 19.0).abs() < 1e-6, "estimate was {estimate}");
    }

    #[test]
    fn secure_selection_stratifies_oversized_clusters_within_the_cap() {
        let ranked: Vec<_> = (0..45)
            .map(|index| (distance(index + 1), identity(index)))
            .collect();
        let radius = distance(40);
        let selected = take_until_secure(&ranked, 8, Some(radius));
        assert_eq!(selected.len(), 32);
        assert!(selected.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert_eq!(selected[0].0, distance(1));
        assert_eq!(selected.last().unwrap().0, distance(40));
        assert_eq!(selected, take_until_secure(&ranked, 8, Some(radius)));

        let capped = take_until_secure(&ranked, 2, Some(Distance::MAX));
        assert_eq!(capped.len(), 8);
    }

    #[test]
    fn unknown_radius_keeps_the_plain_k_selection() {
        let ranked: Vec<_> = (0..5)
            .map(|index| (distance(index + 1), identity(index)))
            .collect();
        assert_eq!(take_until_secure(&ranked, 3, None).len(), 3);
    }
}
