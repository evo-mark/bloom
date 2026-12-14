//! The graphic equaliser: ten peaking filters, an octave apart, applied to
//! everything Bloom plays as it goes to the output device.
//!
//! The gains are set once for the whole program ([`set_equaliser`]); each
//! output picks them up on its next callback and works out filters for its
//! own sample rate. Boosts are matched by turning everything down first, by
//! the most the curve raises any frequency, so the result doesn't clip.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type};

/// The bands' centre frequencies, in Hz.
pub const EQ_BANDS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];
/// The most a band can be raised or lowered, in dB.
pub const EQ_MAX_GAIN: f32 = 12.0;

/// Each band's width: one octave.
const Q: f64 = std::f64::consts::SQRT_2;

/// Gains (dB) for each of [`EQ_BANDS`].
pub type EqGains = [f32; EQ_BANDS.len()];

/// The gains in use (`None`: off), and a count bumped each time they change.
static GAINS: Mutex<Option<EqGains>> = Mutex::new(None);
static VERSION: AtomicU64 = AtomicU64::new(0);

/// Turn the equaliser on with `gains` (dB per band), or off. Takes effect
/// at once, on every output.
pub fn set_equaliser(gains: Option<EqGains>) {
    let gains = gains.map(|g| g.map(|db| db.clamp(-EQ_MAX_GAIN, EQ_MAX_GAIN)));
    let mut current = GAINS.lock().unwrap_or_else(|e| e.into_inner());
    if *current != gains {
        *current = gains;
        VERSION.fetch_add(1, Ordering::Release);
    }
}

fn gains() -> Option<EqGains> {
    *GAINS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One output's equaliser: filters for its rate and channels.
#[derive(Default)]
pub(crate) struct Equaliser {
    /// The [`VERSION`] the filters were made for.
    version: u64,
    /// The rate and channels they were made for.
    format: (u32, usize),
    /// Per band, `None` where it's off (no gain, or above what the rate
    /// can carry)…
    coefficients: Vec<Coefficients<f64>>,
    /// …and per channel, one filter for each of those.
    filters: Vec<Vec<DirectForm2Transposed<f64>>>,
    /// Applied first, to leave room for the boost.
    pre_gain: f64,
    on: bool,
}

impl Equaliser {
    /// Equalise interleaved `samples` in place.
    pub(crate) fn process(&mut self, samples: &mut [f32], rate: u32, channels: usize) {
        let version = VERSION.load(Ordering::Acquire);
        if version != self.version || self.format != (rate, channels) {
            self.retune(version, gains(), rate, channels);
        }
        self.run(samples, channels);
    }

    /// Run the filters as they are over `samples`.
    fn run(&mut self, samples: &mut [f32], channels: usize) {
        if !self.on || channels == 0 {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            for (sample, filters) in frame.iter_mut().zip(&mut self.filters) {
                let mut v = f64::from(*sample) * self.pre_gain;
                for filter in filters.iter_mut() {
                    v = filter.run(v);
                }
                *sample = v as f32;
            }
        }
    }

    /// Make the filters for the gains now set. Filters already running are
    /// retuned, not restarted, so a change doesn't click.
    fn retune(&mut self, version: u64, gains: Option<EqGains>, rate: u32, channels: usize) {
        let reformatted = self.format != (rate, channels);
        self.version = version;
        self.format = (rate, channels);
        let Some(gains) = gains.filter(|g| g.iter().any(|db| db.abs() > 0.01)) else {
            self.on = false;
            self.filters.clear();
            self.coefficients.clear();
            return;
        };
        let coefficients = band_filters(&gains, f64::from(rate));
        let shape_changed = coefficients.len() != self.coefficients.len();
        if reformatted || shape_changed || self.filters.len() != channels {
            self.filters = (0..channels)
                .map(|_| {
                    coefficients
                        .iter()
                        .map(|c| DirectForm2Transposed::<f64>::new(*c))
                        .collect()
                })
                .collect();
        } else {
            for filters in &mut self.filters {
                for (filter, c) in filters.iter_mut().zip(&coefficients) {
                    filter.update_coefficients(*c);
                }
            }
        }
        self.pre_gain = 10f64.powf(-peak_db(&coefficients, f64::from(rate)).max(0.0) / 20.0);
        self.coefficients = coefficients;
        self.on = true;
    }
}

/// A peaking filter for each band that has a gain, and that `rate` can
/// carry (below 45 % of it).
fn band_filters(gains: &EqGains, rate: f64) -> Vec<Coefficients<f64>> {
    EQ_BANDS
        .iter()
        .zip(gains)
        .filter(|(f, db)| db.abs() > 0.01 && f64::from(**f) < rate * 0.45)
        .filter_map(|(f, db)| {
            Coefficients::<f64>::from_params(
                Type::PeakingEQ(f64::from(*db)),
                rate.hz(),
                f64::from(*f).hz(),
                Q,
            )
            .ok()
        })
        .collect()
}

/// The most the filters together raise any frequency (dB), looked at
/// across the audible range.
fn peak_db(filters: &[Coefficients<f64>], rate: f64) -> f64 {
    let top = (rate * 0.45).min(20_000.0);
    (0..=240)
        .map(|i| 20.0 * (top / 20.0).powf(f64::from(i) / 240.0))
        .map(|f| filters.iter().map(|c| response_db(c, f, rate)).sum::<f64>())
        .fold(f64::MIN, f64::max)
}

/// How much `c` raises (or lowers) frequency `f`, in dB.
fn response_db(c: &Coefficients<f64>, f: f64, rate: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f / rate;
    let (cos1, sin1, cos2, sin2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    // H(e^jw) = (b0 + b1 e^-jw + b2 e^-2jw) / (1 + a1 e^-jw + a2 e^-2jw)
    let num_re = c.b0 + c.b1 * cos1 + c.b2 * cos2;
    let num_im = -(c.b1 * sin1 + c.b2 * sin2);
    let den_re = 1.0 + c.a1 * cos1 + c.a2 * cos2;
    let den_im = -(c.a1 * sin1 + c.a2 * sin2);
    let power = (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im);
    10.0 * power.log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set `eq` to `gains`, as [`set_equaliser`] would, without changing
    /// the gains every other test's output uses.
    fn set(eq: &mut Equaliser, gains: Option<EqGains>) {
        let version = eq.version + 1;
        eq.retune(version, gains, 48_000, 2);
    }

    /// The gain a steady tone at `f` comes out with, in dB.
    fn tone_gain(eq: &mut Equaliser, f: f32) -> f32 {
        let rate = 48_000;
        let mut samples: Vec<f32> = (0..rate)
            .flat_map(|i| {
                let v = 0.25 * (2.0 * std::f32::consts::PI * f * i as f32 / rate as f32).sin();
                [v, v]
            })
            .collect();
        eq.run(&mut samples, 2);
        // The last half second, once the filters have settled.
        let tail = &samples[samples.len() / 2..];
        let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
        20.0 * (rms / (0.25 / 2f32.sqrt())).log10()
    }

    #[test]
    fn equalises_and_leaves_headroom() {
        let mut eq = Equaliser::default();
        set(&mut eq, None);
        assert!(tone_gain(&mut eq, 1_000.0).abs() < 0.05, "off: unchanged");

        let mut gains = [0.0; 10];
        gains[5] = -6.0; // 1 kHz
        set(&mut eq, Some(gains));
        let cut = tone_gain(&mut eq, 1_000.0);
        assert!((cut + 6.0).abs() < 0.3, "1 kHz cut: {cut}");
        assert!(
            tone_gain(&mut eq, 16_000.0).abs() < 0.5,
            "elsewhere unchanged"
        );

        // A boost is matched by turning everything down: the boosted band
        // comes out at about its old level, the rest lower.
        gains[5] = 6.0;
        set(&mut eq, Some(gains));
        let boosted = tone_gain(&mut eq, 1_000.0);
        assert!(boosted.abs() < 0.3, "boosted band: {boosted}");
        assert!(tone_gain(&mut eq, 16_000.0) < -5.0);

        set(&mut eq, Some([0.0; 10]));
        assert!(tone_gain(&mut eq, 1_000.0).abs() < 0.05, "flat: unchanged");
    }

    #[test]
    fn bands_above_what_the_rate_carries_are_left_out() {
        let gains = [3.0; 10];
        assert_eq!(band_filters(&gains, 48_000.0).len(), 10);
        // At 22.05 kHz, 16 kHz is past half the rate.
        assert_eq!(band_filters(&gains, 22_050.0).len(), 9);
    }
}
