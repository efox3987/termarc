//! Measuring audio, for tests and tuning: levels, tone detection, clicks.
//!
//! Functions take one channel of samples; use [`channel`] to split interleaved stereo.

/// Channel `c` (0 = left, 1 = right) of interleaved stereo.
pub fn channel(stereo: &[f32], c: usize) -> Vec<f32> {
    stereo.iter().skip(c).step_by(2).copied().collect()
}

/// Peak absolute value.
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Root-mean-square level.
pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / x.len() as f64).sqrt() as f32
}

/// The amplitude of the `freq` Hz component (Goertzel; a pure sine of amplitude `a` at
/// exactly `freq` reads about `a`). A Hann window keeps leakage from neighbours small.
pub fn tone(x: &[f32], rate: u32, freq: f32) -> f32 {
    let n = x.len();
    if n == 0 {
        return 0.0;
    }
    let w = 2.0 * std::f64::consts::PI * f64::from(freq) / f64::from(rate);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    let mut wsum = 0.0f64;
    for (i, &v) in x.iter().enumerate() {
        let hann = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos();
        wsum += hann;
        let s = f64::from(v) * hann + coeff * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (2.0 * power.max(0.0).sqrt() / wsum) as f32
}

/// The strongest frequency between `lo` and `hi` Hz, searched in `step` Hz increments.
pub fn dominant(x: &[f32], rate: u32, lo: f32, hi: f32, step: f32) -> f32 {
    let mut best = (lo, 0.0f32);
    let mut f = lo;
    while f <= hi {
        let a = tone(x, rate, f);
        if a > best.1 {
            best = (f, a);
        }
        f += step;
    }
    best.0
}

/// The largest jump between consecutive samples (a click shows up as a big one).
pub fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

/// Index of the first sample whose magnitude exceeds `threshold`.
pub fn onset(x: &[f32], threshold: f32) -> Option<usize> {
    x.iter().position(|s| s.abs() > threshold)
}

/// Energy above `cutoff` Hz relative to the total (0..1), by a one-pole high-pass: a rough
/// "brightness" measure for checking filters and occlusion.
pub fn brightness(x: &[f32], rate: u32, cutoff: f32) -> f32 {
    let total = rms(x);
    if total == 0.0 {
        return 0.0;
    }
    let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
    let dt = 1.0 / rate as f32;
    let a = rc / (rc + dt);
    let mut y = 0.0f32;
    let mut prev = x[0];
    let mut hp = Vec::with_capacity(x.len());
    for &v in x {
        y = a * (y + v - prev);
        prev = v;
        hp.push(y);
    }
    rms(&hp) / total
}
