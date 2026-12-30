//! Parallel resonances shared by all voices of a synth.
use super::Articulation;
use crate::filter::BandPass;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formant {
    pub frequency_hz: u16,
    pub bandwidth_hz: u16,
    pub level_db: i8,
}

impl Formant {
    pub const FREQUENCY: RangeInclusive<u16> = 50..=10000;
    pub const BANDWIDTH: RangeInclusive<u16> = 20..=2000;
    pub const LEVEL: RangeInclusive<i8> = -60..=12;

    pub(crate) const fn new(frequency_hz: u16, bandwidth_hz: u16, level_db: i8) -> Self {
        Self {
            frequency_hz,
            bandwidth_hz,
            level_db,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formants {
    pub mix: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub articulation: Option<Articulation>,
    pub bands: [Formant; 5],
}

impl Default for Formants {
    fn default() -> Self {
        // Open "ah" starting point for the sound designer.
        Self {
            mix: 100,
            articulation: None,
            bands: [
                Formant::new(800, 160, 0),
                Formant::new(1150, 180, -2),
                Formant::new(2800, 220, -6),
                Formant::new(3500, 240, -12),
                Formant::new(4950, 260, -20),
            ],
        }
    }
}

impl Formants {
    pub fn validate(&self) -> Result<(), String> {
        if self.mix > 100 {
            return Err("Formant mix must be 0–100%".into());
        }
        if let Some(art) = self.articulation {
            Articulation::validate_transition(art.transition_ms)?;
        }
        for (index, band) in self.bands.iter().enumerate() {
            let number = index + 1;
            if !Formant::FREQUENCY.contains(&band.frequency_hz) {
                let (min, max) = Formant::FREQUENCY.into_inner();
                return Err(format!("Formant {number} frequency must be {min}–{max} Hz"));
            }
            if !Formant::BANDWIDTH.contains(&band.bandwidth_hz) {
                let (min, max) = Formant::BANDWIDTH.into_inner();
                return Err(format!("Formant {number} bandwidth must be {min}–{max} Hz"));
            }
            if !Formant::LEVEL.contains(&band.level_db) {
                let (min, max) = Formant::LEVEL.into_inner();
                return Err(format!(
                    "Formant {number} level must be {min} to {max:+} dB"
                ));
            }
        }
        Ok(())
    }
}

pub(super) type Body = Resonators<6>;
pub(crate) type Vowels = Resonators<5>;

pub(crate) struct Resonators<const N: usize> {
    bands: [Formant; N],
    modes: [(BandPass, f64); N],
    dry: f64,
    wet: f64,
    rate: u32,
    remaining: u32,
}

impl<const N: usize> Default for Resonators<N> {
    fn default() -> Self {
        Self {
            bands: [Formant::new(0, 0, 0); N],
            modes: std::array::from_fn(|_| Default::default()),
            dry: 1.,
            wet: 0.,
            rate: 0,
            remaining: 0,
        }
    }
}

impl Body {
    pub fn set_amount(&mut self, percent: u8) {
        // A wooden body adds resonance while keeping the direct signal.
        self.configure(
            [
                Formant::new(93, 14, 0),
                Formant::new(148, 19, 0),
                Formant::new(223, 24, 0),
                Formant::new(349, 34, 0),
                Formant::new(548, 55, 0),
                Formant::new(895, 90, 0),
            ],
            1.,
            f64::from(percent) / 100.,
        );
    }
}

impl Vowels {
    pub fn set_formants(&mut self, settings: Option<Formants>) {
        if let Some(settings) = settings {
            let wet = f64::from(settings.mix) / 100.;
            self.configure(settings.bands, 1. - wet, wet);
        } else {
            self.wet = 0.;
            self.reset();
        }
    }
}

impl<const N: usize> Resonators<N> {
    fn configure(&mut self, bands: [Formant; N], dry: f64, wet: f64) {
        self.dry = dry;
        self.wet = wet;
        if self.bands != bands {
            self.rate = 0;
            self.bands = bands;
            self.reset();
        } else if wet == 0. {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.remaining = 0;
        for (mode, _) in &mut self.modes {
            mode.reset();
        }
    }

    pub fn is_active(&self) -> bool {
        self.remaining > 0
    }

    pub fn process(&mut self, input: f64, rate: u32) -> f64 {
        if self.wet == 0. {
            return input;
        }
        if input.abs() > 1e-12 {
            // Bound the tail so a released player can retire even with a filter enabled.
            self.remaining = rate.div_ceil(4);
        } else if self.is_active() {
            self.remaining -= 1;
        } else {
            return input;
        }
        if self.rate != rate {
            self.rate = rate;
            self.modes = self.bands.map(|band| {
                (
                    BandPass::resonance(band.frequency_hz.into(), band.bandwidth_hz.into(), rate),
                    10_f64.powf(f64::from(band.level_db) / 20.),
                )
            });
        }
        let shaped: f64 = self
            .modes
            .iter_mut()
            .map(|(mode, gain)| mode.process(input) * *gain)
            .sum();
        if !self.is_active() {
            self.reset();
        }
        self.dry * input + self.wet * shaped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vowel_peaks_follow_the_band_center_at_each_rate() {
        for rate in [8000, 44100, 48000] {
            let energy = |hz: f64| {
                let mut bank = Vowels::default();
                bank.set_formants(Some(Formants::default()));
                (0..rate / 10)
                    .map(|i| {
                        let input =
                            (std::f64::consts::TAU * hz * f64::from(i) / f64::from(rate)).sin();
                        bank.process(input, rate).powi(2)
                    })
                    .sum::<f64>()
            };
            assert!(energy(800.) > 10. * energy(400.));
        }
    }

    #[test]
    fn bypass_clears_the_tail_and_preserves_dry_samples() {
        let mut bank = Vowels::default();
        for bypass in [
            None,
            Some(Formants {
                mix: 0,
                ..Default::default()
            }),
        ] {
            bank.set_formants(Some(Formants::default()));
            assert_ne!(bank.process(1., 44100), 1.);
            assert!(bank.is_active());
            bank.set_formants(bypass);
            assert_eq!(bank.process(0.75, 44100), 0.75);
            assert!(!bank.is_active());
            bank.set_formants(Some(Formants::default()));
            assert_eq!(bank.process(0., 44100), 0.);
        }
    }

    #[test]
    fn invalid_band_and_mix_are_rejected() {
        let mut settings = Formants {
            mix: 101,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
        settings.mix = 100;
        settings.bands[2].bandwidth_hz = 0;
        assert!(settings.validate().unwrap_err().contains("Formant 3"));
    }

    #[test]
    fn resonance_rings_then_returns_to_silence_at_each_sample_rate() {
        let mut body = Body::default();
        assert_eq!(body.process(1., 44100), 1.);
        assert!(!body.is_active());
        body.set_amount(24);
        for rate in [8000, 44100, 48000] {
            let peak = body.process(1., rate);
            assert!(peak > 1.);
            assert!(body.process(0., rate).abs() > 1e-5);
            for _ in 1..rate / 4 {
                assert!(body.process(0., rate).is_finite());
            }
            assert!(!body.is_active());
            assert_eq!(body.process(0., rate), 0.);
            assert_eq!(body.process(1., rate), peak);
            body.set_amount(0);
            body.set_amount(24);
            assert_eq!(body.process(0., rate), 0.);
        }
    }
}
