//! DHT size estimation from closest-node lookup samples.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use super::distance::{MAX_DISTANCE, distance_fraction, distance_from_fraction};

/// Maximum number of recent samples retained by the estimator.
const SAMPLE_WINDOW: usize = 32;
/// Relative standard deviation fit from Mainline simulations.
const STD_DEV_FACTOR: f64 = 0.281;
const STD_DEV_EXPONENT: f64 = -0.529;

/// Rolling estimator of the expected K-th closest distance and DHT size.
///
/// Localized vertical attacks make the closest distances very small, which
/// makes a per-query size estimate much too large. Selection uses the largest
/// recent expected-distance sample so poisoned samples cannot shrink the
/// selection radius; the reported DHT size uses the median per-lookup estimate
/// so isolated poisoned samples do not blow up the displayed size.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DhtSizeEstimator {
    samples: VecDeque<u128>,
}

impl DhtSizeEstimator {
    pub(crate) fn observe(&mut self, distances: &[u128], k: usize) {
        let count = distances.len();
        if count == 0 || k == 0 || count < k {
            return;
        }
        let mut weighted = 0.0;
        for (index, distance) in distances.iter().enumerate() {
            weighted += (index + 1) as f64 * distance_fraction(*distance);
        }
        // For m samples, the least-squares estimate of N + 1 is
        // C * keyspace / sum(i * d_i), so E[D_k] = k * sum(i * d_i) / C.
        let count_u = count as f64;
        let order_constant = count_u * (count_u + 1.0) * (2.0 * count_u + 1.0) / 6.0;
        let radius = k as f64 * weighted / order_constant;
        if !radius.is_finite() || radius <= 0.0 {
            return;
        }
        self.samples.push_back(distance_from_fraction(radius));
        if self.samples.len() > SAMPLE_WINDOW {
            self.samples.pop_front();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub(crate) fn estimated_radius(&self) -> u128 {
        let mut radii: Vec<f64> = self
            .samples
            .iter()
            .map(|sample| distance_fraction(*sample))
            .collect();
        median(&mut radii)
            .map(distance_from_fraction)
            .unwrap_or(MAX_DISTANCE)
    }

    /// Robust estimate of the uniformly distributed background DHT size.
    ///
    /// Uses the median of the per-lookup size estimates rather than the
    /// conservative maximum radius used for selection. The latter guarantees
    /// a wide selection range but biases the reported population low. The
    /// median ignores isolated Sybil-cluster lookups, whose tiny radii imply
    /// enormous sizes, as long as they are not the majority of observations.
    ///
    /// Ring distance counts nodes on both sides of the target, so the expected
    /// K-th ring distance is `k / (2 * (N + 1))` of the keyspace.
    /// Relative standard deviation of the DHT size estimate, as a fraction of
    /// the estimated population. Empirically `0.281 * samples ^ -0.529`.
    pub(crate) fn dht_size_relative_std_dev(&self) -> f64 {
        if self.samples.is_empty() {
            return 1.0;
        }
        STD_DEV_FACTOR * (self.samples.len() as f64).powf(STD_DEV_EXPONENT)
    }

    pub(crate) fn dht_size_estimate(&self, k: usize) -> f64 {
        if k == 0 {
            return 1.0;
        }
        let mut estimates: Vec<f64> = self
            .samples
            .iter()
            .filter_map(|sample| {
                let fraction = distance_fraction(*sample);
                if !fraction.is_finite() || fraction <= 0.0 {
                    return None;
                }
                let estimate = k as f64 / (2.0 * fraction) - 1.0;
                estimate.is_finite().then_some(estimate.max(1.0))
            })
            .collect();
        median(&mut estimates)
            .filter(|median| median.is_finite())
            .map(|median| median.max(1.0))
            .unwrap_or(1.0)
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(byte: u8) -> u128 {
        u128::from(byte) << 120
    }

    #[test]
    fn estimator_ignores_a_later_poisoned_cluster() {
        let mut estimator = DhtSizeEstimator::default();
        let honest = [distance(0x10), distance(0x20), distance(0x30)];
        estimator.observe(&honest, 3);
        let before = estimator.estimated_radius();
        assert!(!estimator.is_empty());
        estimator.observe(&honest, 3);
        estimator.observe(&[distance(1), distance(2), distance(3)], 3);
        assert_eq!(estimator.estimated_radius(), before);
    }

    #[test]
    fn estimator_reports_median_dht_size() {
        let mut estimator = DhtSizeEstimator::default();
        let distances = [
            distance_from_fraction(0.025),
            distance_from_fraction(0.05),
            distance_from_fraction(0.075),
        ];
        estimator.observe(&distances, 3);
        let first = estimator.dht_size_estimate(3);
        assert!((first - 19.0).abs() < 1e-6, "estimate was {first}");
        estimator.observe(&distances, 3);
        let estimate = estimator.dht_size_estimate(3);
        assert!((estimate - 19.0).abs() < 1e-6, "estimate was {estimate}");
    }

    #[test]
    fn dht_size_estimate_ignores_isolated_poisoned_samples() {
        let mut estimator = DhtSizeEstimator::default();
        let honest = [
            distance_from_fraction(0.025),
            distance_from_fraction(0.05),
            distance_from_fraction(0.075),
        ];
        let poisoned = [
            distance_from_fraction(0.000_001),
            distance_from_fraction(0.000_002),
            distance_from_fraction(0.000_003),
        ];
        estimator.observe(&honest, 3);
        estimator.observe(&honest, 3);
        let before = estimator.dht_size_estimate(3);
        estimator.observe(&poisoned, 3);
        let after = estimator.dht_size_estimate(3);
        assert!((after - before).abs() < 1e-6, "{after} != {before}");
    }

    #[test]
    fn dht_size_estimate_does_not_inherit_secure_radius_bias() {
        let mut estimator = DhtSizeEstimator::default();
        let tiny_network = [
            distance_from_fraction(0.15),
            distance_from_fraction(0.18),
            distance_from_fraction(0.20),
        ];
        let honest = [
            distance_from_fraction(0.025),
            distance_from_fraction(0.05),
            distance_from_fraction(0.075),
        ];
        estimator.observe(&tiny_network, 3);
        estimator.observe(&honest, 3);
        estimator.observe(&honest, 3);
        let estimate = estimator.dht_size_estimate(3);
        assert!((estimate - 19.0).abs() < 1e-6, "estimate was {estimate}");
    }
}
