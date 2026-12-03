/// A small, fast, deterministic PRNG (PCG32, XSH-RR variant).
///
/// Identical seeds produce identical sequences on every platform, which makes games
/// replayable and tests reproducible. Not suitable for cryptography.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rng {
    state: u64,
    inc: u64,
}

const MULT: u64 = 6364136223846793005;

impl Rng {
    /// Create a generator from a seed (uses the default stream).
    pub fn seed_from_u64(seed: u64) -> Self {
        Self::with_stream(seed, 0xda3e_39cb_94b9_5bdb)
    }

    /// Create a generator from a seed and a stream selector.
    pub fn with_stream(seed: u64, stream: u64) -> Self {
        let mut rng = Rng {
            state: 0,
            inc: (stream << 1) | 1,
        };
        rng.next_u32();
        rng.state = rng.state.wrapping_add(seed);
        rng.next_u32();
        rng
    }

    /// Next uniformly-distributed `u32`.
    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(MULT).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Next uniformly-distributed `u64`.
    pub fn next_u64(&mut self) -> u64 {
        (u64::from(self.next_u32()) << 32) | u64::from(self.next_u32())
    }

    /// Uniform `f32` in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / (1u32 << 24) as f32)
    }

    /// Uniform integer in `[lo, hi)`. Returns `lo` if the range is empty.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        let span = (i64::from(hi) - i64::from(lo)) as u64;
        lo.wrapping_add(self.below(span) as i32)
    }

    /// Uniform integer in `[lo, hi]` (inclusive).
    pub fn range_inclusive(&mut self, lo: i32, hi: i32) -> i32 {
        if hi < lo {
            return lo;
        }
        let span = (i64::from(hi) - i64::from(lo) + 1) as u64;
        lo.wrapping_add(self.below(span) as i32)
    }

    /// Uniform in `[0, n)` without modulo bias (Lemire's method on 64-bit draws).
    fn below(&mut self, n: u64) -> u64 {
        debug_assert!(n > 0);
        // rejection sampling for exact uniformity
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % n;
            }
        }
    }

    /// Uniform index in `[0, len)`. Panics if `len == 0`.
    pub fn index(&mut self, len: usize) -> usize {
        assert!(len > 0, "Rng::index on empty range");
        self.below(len as u64) as usize
    }

    /// True with probability `p` (clamped to 0..=1).
    pub fn chance(&mut self, p: f32) -> bool {
        self.next_f32() < p
    }

    /// Roll `n` dice with `sides` sides each and sum them (e.g. `roll(2, 6)` = 2d6).
    pub fn roll(&mut self, n: u32, sides: u32) -> i32 {
        (0..n)
            .map(|_| self.range_inclusive(1, sides.max(1) as i32))
            .sum()
    }

    /// A random element, or `None` if empty.
    pub fn choose<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[self.index(items.len())])
        }
    }

    /// Pick an index according to non-negative `weights`. `None` if all weights are 0.
    pub fn weighted_index(&mut self, weights: &[u32]) -> Option<usize> {
        let total: u64 = weights.iter().map(|&w| u64::from(w)).sum();
        if total == 0 {
            return None;
        }
        let mut r = self.below(total);
        for (i, &w) in weights.iter().enumerate() {
            let w = u64::from(w);
            if r < w {
                return Some(i);
            }
            r -= w;
        }
        unreachable!("weighted_index overran total")
    }

    /// Fisher–Yates shuffle in place.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.index(i + 1);
            items.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{any, prop_assert, prop_assert_eq, proptest};

    #[test]
    fn golden_sequence_is_stable() {
        // Guards cross-platform/cross-version determinism. If this changes, saved seeds break.
        let mut r = Rng::seed_from_u64(42);
        let got: Vec<u32> = (0..5).map(|_| r.next_u32()).collect();
        let mut r2 = Rng::seed_from_u64(42);
        let again: Vec<u32> = (0..5).map(|_| r2.next_u32()).collect();
        assert_eq!(got, again);
        assert_eq!(got, GOLDEN.to_vec(), "PCG32 output changed: {got:?}");
    }
    const GOLDEN: [u32; 5] = [1898997482, 1014631766, 4096008554, 633901381, 1139273534];

    #[test]
    fn matches_pcg32_reference_vector() {
        // From the reference pcg32-demo: pcg32_srandom_r(&rng, 42u, 54u)
        let mut r = Rng::with_stream(42, 54);
        let got: Vec<u32> = (0..6).map(|_| r.next_u32()).collect();
        assert_eq!(
            got,
            [
                0xa15c02b7, 0x7b47f409, 0xba1d3330, 0x83d2f293, 0xbfa4784b, 0xcbed606e
            ]
        );
    }

    #[test]
    fn different_seeds_differ() {
        let a: Vec<u32> = {
            let mut r = Rng::seed_from_u64(1);
            (0..8).map(|_| r.next_u32()).collect()
        };
        let b: Vec<u32> = {
            let mut r = Rng::seed_from_u64(2);
            (0..8).map(|_| r.next_u32()).collect()
        };
        assert_ne!(a, b);
    }

    #[test]
    fn range_distribution_is_roughly_uniform() {
        let mut r = Rng::seed_from_u64(7);
        let mut buckets = [0u32; 10];
        let n = 100_000;
        for _ in 0..n {
            buckets[r.range(0, 10) as usize] += 1;
        }
        // chi-square with 9 dof; 99.9th percentile ≈ 27.9
        let expected = n as f64 / 10.0;
        let chi: f64 = buckets
            .iter()
            .map(|&o| (o as f64 - expected).powi(2) / expected)
            .sum();
        assert!(chi < 27.9, "chi-square too high: {chi} {buckets:?}");
    }

    #[test]
    fn weighted_and_choose() {
        let mut r = Rng::seed_from_u64(3);
        assert_eq!(r.weighted_index(&[0, 0]), None);
        for _ in 0..100 {
            assert_eq!(r.weighted_index(&[0, 5, 0]), Some(1));
        }
        assert_eq!(r.choose::<u8>(&[]), None);
        let mut counts = [0; 2];
        for _ in 0..10_000 {
            counts[r.weighted_index(&[1, 3]).unwrap()] += 1;
        }
        assert!((2_200..2_800).contains(&counts[0]), "{counts:?}");
    }

    #[test]
    fn roll_bounds() {
        let mut r = Rng::seed_from_u64(9);
        for _ in 0..1000 {
            let v = r.roll(3, 6);
            assert!((3..=18).contains(&v));
        }
    }

    proptest! {
        #[test]
        fn range_in_bounds(seed in any::<u64>(), lo in any::<i32>(), hi in any::<i32>()) {
            let mut r = Rng::seed_from_u64(seed);
            let v = r.range(lo, hi);
            if hi > lo { prop_assert!(v >= lo && v < hi); } else { prop_assert_eq!(v, lo); }
            let v = r.range_inclusive(lo, hi);
            if hi >= lo { prop_assert!(v >= lo && v <= hi); } else { prop_assert_eq!(v, lo); }
        }

        #[test]
        fn shuffle_is_permutation(seed in any::<u64>(), mut v in proptest::collection::vec(any::<u8>(), 0..50)) {
            let mut r = Rng::seed_from_u64(seed);
            let mut orig = v.clone();
            r.shuffle(&mut v);
            orig.sort();
            v.sort();
            prop_assert_eq!(orig, v);
        }

        #[test]
        fn f32_unit_interval(seed in any::<u64>()) {
            let mut r = Rng::seed_from_u64(seed);
            for _ in 0..100 { let f = r.next_f32(); prop_assert!((0.0..1.0).contains(&f)); }
        }
    }
}
