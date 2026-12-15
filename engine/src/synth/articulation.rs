//! The consonant belongs to a single strike. Once it opens, the shared
//! vowel bank handles the sustain and release as usual.
use super::Formants;
use crate::filter::BandPass;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Consonant {
    B,
    D,
    M,
    L,
    N,
    H,
    T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Articulation {
    pub consonant: Consonant,
    pub transition_ms: u8,
}

impl Articulation {
    pub const DURATION: std::ops::RangeInclusive<u8> = 20..=150;
}

pub(crate) struct OnsetSettings {
    articulation: Articulation,
    mix: f64,
    targets: [f64; 2],
}

impl OnsetSettings {
    pub fn from_formants(settings: Formants) -> Option<Self> {
        if settings.mix == 0 {
            return None;
        }
        Some(Self {
            articulation: settings.articulation?,
            mix: f64::from(settings.mix) / 100.,
            targets: [
                settings.bands[0].frequency_hz.into(),
                settings.bands[1].frequency_hz.into(),
            ],
        })
    }
}

/// The moving resonances are already filtered. Keep them separate so they
/// don't go through the fixed vowel filters a second time.
#[derive(Default, Clone, Copy)]
pub(crate) struct VoiceSample {
    pub source: f64,
    pub onset: f64,
}

impl VoiceSample {
    pub fn add(&mut self, other: Self) {
        self.source += other.source;
        self.onset += other.onset;
    }

    pub fn blend(self, incoming: Self, weight: f64) -> Self {
        Self {
            source: self.source * weight + incoming.source * (1. - weight),
            onset: self.onset * weight + incoming.onset * (1. - weight),
        }
    }
}

#[derive(Default)]
pub(crate) struct Onset {
    first: BandPass,
    second: BandPass,
    // Suppresses a frequency band for M, N and L. Shapes the air for other onsets.
    color: BandPass,
    noise_state: u64,
    source_level: f64,
    last_tuning: Option<(Consonant, u8)>,
}

impl Onset {
    pub fn reset(&mut self) {
        self.last_tuning = None;
        self.source_level = 0.;
        self.first.reset();
        self.second.reset();
        self.color.reset();
    }

    // Follow the source over a few milliseconds. This keeps the air audible
    // across zero crossings and silent when the oscillators are muted.
    fn air(&mut self, input: f64, rate: u32) -> f64 {
        let follow = (350. / f64::from(rate)).min(1.);
        self.source_level += follow * (input.abs() - self.source_level);
        self.source_level * crate::waveform::white_noise(&mut self.noise_state)
    }

    fn excitation(&mut self, c: Consonant, input: f64, rate: u32, glide: f64) -> f64 {
        match c {
            // A partial notch in the voiced source opens up with the vowel.
            Consonant::M | Consonant::N | Consonant::L => {
                let depth = if c == Consonant::L { 0.65 } else { 0.95 };
                input - depth * (1. - glide) * self.color.process(input)
            }
            Consonant::H | Consonant::T => self.air(input, rate),
            _ => input,
        }
    }

    pub fn render(
        &mut self,
        input: f64,
        time: f64,
        rate: u32,
        settings: &OnsetSettings,
    ) -> VoiceSample {
        let articulation = settings.articulation;
        let ms = time * 1000.;
        let progress = ms / f64::from(articulation.transition_ms);
        if progress >= 1. {
            return VoiceSample {
                source: input,
                onset: 0.,
            };
        }
        let c = articulation.consonant;
        // Starting points inspired by https://www.phon.ox.ac.uk/jcoleman/consonant_acoustics.htm
        let (closure, first_hz, second_hz, color_hz, width) = match c {
            Consonant::B => (0.36, 210., 620., 1050., 1750.),
            Consonant::D => (0.20, 250., 1850., 3650., 1800.),
            Consonant::M => (0.58, 250., 1080., 900., 520.),
            Consonant::N => (0.49, 275., 2050., 1550., 440.),
            Consonant::L => (0.39, 365., 1490., 2500., 750.),
            Consonant::H => (0.18, settings.targets[0], settings.targets[1], 2300., 2350.),
            Consonant::T => (0.23, 260., 1890., 3450., 1950.),
        };
        let opening = ((progress - closure) / (1. - closure)).max(0.);
        let elapsed = ms - closure * f64::from(articulation.transition_ms);
        let glide = match c {
            Consonant::B | Consonant::L => opening * (2. - opening),
            // Open quickly after the hum, leaving time to hear the full vowel.
            Consonant::M | Consonant::N => 1. - (1. - opening).powi(3),
            _ => opening * opening * (3. - 2. * opening),
        };
        // Retune at millisecond intervals, retaining filter history.
        let tuning = (c, ms as u8);
        if self.last_tuning != Some(tuning) {
            let shift =
                |start: f64, index: usize| start + glide * (settings.targets[index] - start);
            self.first.retune(shift(first_hz, 0), 145., rate);
            self.second.retune(shift(second_hz, 1), 195., rate);
            if self.last_tuning.is_none_or(|(last, _)| last != c) {
                self.color = BandPass::resonance(color_hz, width, rate);
            }
            self.last_tuning = Some(tuning);
        }
        let excitation = self.excitation(c, input, rate, glide);
        let low = self.first.process(excitation);
        let high = self.second.process(excitation);
        let shaped = match c {
            Consonant::M => (0.47 + 0.30 * glide) * low + (0.035 + 0.67 * glide) * high,
            Consonant::N => (0.45 + 0.25 * glide) * low + (0.56 + 0.25 * glide) * high,
            Consonant::L => {
                // A small dip as the tongue releases separates L from a sustained vowel.
                let release = 1. - 0.38 * (1. - (elapsed / 6.).abs()).max(0.);
                release * (0.64 * low + 0.78 * high)
            }
            Consonant::H => {
                // Breath follows the target vowel before voicing fades in.
                let breath = 1.25 * (low + high) + 0.44 * self.color.process(excitation);
                breath * (progress * 6.).min(1.)
            }
            Consonant::T => {
                // A brief high burst followed by softer aspiration.
                let burst =
                    (elapsed / 0.7).clamp(0., 1.) * (1. - elapsed / 9.).clamp(0., 1.).powi(2);
                let hiss = (elapsed / 3.).clamp(0., 1.) * (1. - opening).powi(2);
                let bright = self.color.process(excitation);
                2.65 * burst * bright + hiss * (0.85 * bright + 1.1 * high + 0.45 * low)
            }
            Consonant::B => {
                // Keep a little low voicing behind the closure. Release the pressure
                // with diffuse air, then let the pitched resonances take over.
                let pop = (elapsed / 0.8).clamp(0., 1.) * (1. - elapsed / 7.).clamp(0., 1.).powi(2);
                let air = self.air(input, rate);
                let voiced = (elapsed / 4.).clamp(0., 1.);
                (0.15 + 0.65 * voiced) * low
                    + 0.9 * voiced * high
                    + 3.2 * pop * self.color.process(air)
            }
            Consonant::D => {
                let burst = (1. - ((elapsed - 3.) / 5.).abs()).max(0.);
                let opening_gain = (opening * 6.).min(1.);
                (0.10 + 0.75 * opening_gain) * low
                    + opening_gain * high
                    + 1.4 * burst * self.color.process(input)
            }
        };
        let amount = (1. - glide) * settings.mix;
        VoiceSample {
            source: input * (1. - amount),
            onset: amount * shaped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        synth::{Synth, ToneFilter, VoiceMode},
        waveform::Waveform,
    };

    fn vocal(mode: VoiceMode, consonant: Option<Consonant>, mix: u8) -> Synth {
        let mut synth = Synth::new(2, Waveform::Sawtooth, mode);
        let articulation = consonant.map(|consonant| Articulation {
            consonant,
            transition_ms: 60,
        });
        synth.set_tone(
            ToneFilter::Off,
            0,
            Some(Formants {
                articulation,
                mix,
                ..Default::default()
            }),
        );
        synth
    }

    #[test]
    fn b_has_a_quiet_closure() {
        let rate = 48000;
        for hz in [165., 220., 330.] {
            let mut synth = vocal(VoiceMode::Monophonic, Some(Consonant::B), 100);
            synth.note_on(1, hz, 1., 1., rate);
            let samples: Vec<_> = (0..48 * 40).map(|_| synth.next_sample(rate)).collect();
            let energy = |start: usize| {
                samples[start * 48..(start + 8) * 48]
                    .iter()
                    .map(|s| s * s)
                    .sum::<f64>()
            };
            assert!(energy(23) > 4. * energy(12));
        }
    }

    #[test]
    fn muting_mid_consonant_clears_filter_history_and_breath() {
        let mut bank = crate::oscillator::OscillatorBank::from(Waveform::Sawtooth);
        bank.active_mut()[0].preview_muted = true;
        for consonant in [
            Consonant::B,
            Consonant::D,
            Consonant::M,
            Consonant::N,
            Consonant::L,
            Consonant::H,
            Consonant::T,
        ] {
            let mut synth = vocal(VoiceMode::Monophonic, Some(consonant), 100);
            synth.note_on(1, 220., 1., 1., 48000);
            for _ in 0..48 * 18 {
                synth.next_sample(48000);
            }
            synth.set_oscillators(bank);
            for _ in 0..48 * 50 {
                assert_eq!(synth.next_sample(48000), 0., "{consonant:?}");
            }
        }
    }

    #[test]
    fn t_has_a_gap_and_brief_burst_while_h_sustains_breath() {
        for rate in [8000, 44100, 48000] {
            let energy = |consonant| {
                let mut synth = vocal(VoiceMode::Polyphonic, Some(consonant), 100);
                synth.note_on(1, 220., 1., 1., rate);
                let mut windows = [0.; 3];
                for i in 0..rate * 36 / 1000 {
                    let window = (i * 1000 / rate / 12) as usize;
                    windows[window] += synth.next_sample(rate).powi(2);
                }
                windows
            };
            let [gap, burst, tail] = energy(Consonant::T);
            assert_eq!(gap, 0.);
            assert!(burst > tail);
            assert!(energy(Consonant::H).iter().all(|v| *v > 0.));
        }
    }

    #[test]
    fn consonants_differ_on_attack_then_resolve_to_the_same_vowel() {
        for rate in [8000, 44100, 48000] {
            let render = |c| {
                let mut synth = vocal(VoiceMode::Polyphonic, c, 100);
                synth.note_on(1, 220., 1., 1., rate);
                (0..rate / 4)
                    .map(|_| synth.next_sample(rate))
                    .collect::<Vec<_>>()
            };
            let sounds = [
                None,
                Some(Consonant::B),
                Some(Consonant::D),
                Some(Consonant::M),
                Some(Consonant::L),
                Some(Consonant::N),
                Some(Consonant::H),
                Some(Consonant::T),
            ]
            .map(render);
            for (i, a) in sounds.iter().enumerate() {
                for b in &sounds[..i] {
                    let attack = rate as usize * 60 / 1000;
                    assert!(a[..attack].iter().zip(b).any(|(x, y)| (x - y).abs() > 0.01));
                    assert!(
                        a.iter()
                            .zip(b)
                            .skip(rate as usize / 5)
                            .all(|(x, y)| (x - y).abs() < 1e-6)
                    );
                }
            }
        }
    }

    #[test]
    fn articulation_is_per_strike_and_legato_stays_connected() {
        for mode in [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ] {
            let mut a = vocal(mode, Some(Consonant::D), 100);
            let mut b = vocal(mode, None, 100);
            for synth in [&mut a, &mut b] {
                synth.note_on(1, 220., 1., 1., 8000);
                for _ in 0..2000 {
                    synth.next_sample(8000);
                }
                synth.note_on(2, 330., 1., 1., 8000);
            }
            let difference = (0..480)
                .map(|_| (a.next_sample(8000) - b.next_sample(8000)).abs())
                .fold(0., f64::max);
            assert_eq!(difference > 0.01, mode != VoiceMode::Legato);
        }
    }

    #[test]
    fn zero_mix_is_exact_and_invalid_durations_are_rejected() {
        let mut a = vocal(VoiceMode::Polyphonic, Some(Consonant::M), 0);
        let mut b = vocal(VoiceMode::Polyphonic, None, 0);
        for synth in [&mut a, &mut b] {
            synth.note_on(1, 220., 1., 1., 44100);
        }
        for _ in 0..5000 {
            assert_eq!(a.next_sample(44100), b.next_sample(44100));
        }
        for transition_ms in [0, 19, 151, 255] {
            let settings = Formants {
                articulation: Some(Articulation {
                    consonant: Consonant::D,
                    transition_ms,
                }),
                ..Default::default()
            };
            assert!(settings.validate().is_err());
        }
    }
}
