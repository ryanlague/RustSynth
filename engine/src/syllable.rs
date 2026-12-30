//! A syllable describes pronunciation independently of its oscillator source.
use crate::synth::{Formant, Formants};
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
    /// Transition used when adding a syllable without a consonant.
    pub const DEFAULT_TRANSITION_MS: u8 = 65;
    /// Allowed transition duration in milliseconds.
    pub const DURATION: std::ops::RangeInclusive<u8> = 20..=150;

    pub(crate) fn validate_transition(ms: u8) -> Result<(), String> {
        if !Self::DURATION.contains(&ms) {
            return Err(format!(
                "Syllable transitions must be {}–{} ms",
                Self::DURATION.start(),
                Self::DURATION.end()
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Vowel {
    Ah,
    Ee,
    Oh,
    Oo,
    Custom,
}

impl Vowel {
    pub const STANDARD: [Self; 4] = [Self::Ah, Self::Ee, Self::Oh, Self::Oo];

    pub fn identify(bands: &[Formant; 5]) -> Self {
        Self::STANDARD
            .into_iter()
            .find(|v| v.bands(*bands) == *bands)
            .unwrap_or(Self::Custom)
    }

    pub fn bands(self, custom: [Formant; 5]) -> [Formant; 5] {
        match self {
            Self::Ah => [
                Formant::new(735, 105, 2),
                Formant::new(1190, 135, 4),
                Formant::new(2650, 165, -3),
                Formant::new(3350, 190, -8),
                Formant::new(4450, 210, -16),
            ],
            Self::Ee => [
                Formant::new(285, 90, 1),
                Formant::new(2380, 160, 9),
                Formant::new(3030, 175, 4),
                Formant::new(3650, 190, -8),
                Formant::new(4550, 240, -15),
            ],
            Self::Oh => [
                Formant::new(515, 95, 1),
                Formant::new(945, 115, 0),
                Formant::new(2550, 165, -11),
                Formant::new(3340, 210, -17),
                Formant::new(4400, 235, -22),
            ],
            Self::Oo => [
                Formant::new(305, 75, 1),
                Formant::new(690, 90, -6),
                Formant::new(2400, 140, -18),
                Formant::new(3200, 180, -23),
                Formant::new(4300, 205, -28),
            ],
            Self::Custom => custom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Syllable {
    pub vowel: Vowel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consonant: Option<Consonant>,
    pub transition_ms: u8,
}

impl Syllable {
    pub fn from_formants(f: Formants) -> Self {
        Self {
            vowel: Vowel::identify(&f.bands),
            consonant: f.articulation.map(|a| a.consonant),
            transition_ms: f
                .articulation
                .map_or(Articulation::DEFAULT_TRANSITION_MS, |a| a.transition_ms),
        }
    }

    pub fn apply(self, mut base: Formants) -> Formants {
        base.bands = self.vowel.bands(base.bands);
        base.articulation = self.consonant.map(|consonant| Articulation {
            consonant,
            transition_ms: self.transition_ms,
        });
        base
    }
}

impl std::fmt::Display for Syllable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Some(c) = self.consonant else {
            return write!(f, "{:?}", self.vowel);
        };
        let ending = match self.vowel {
            Vowel::Ah => "a",
            Vowel::Oh => "oh",
            Vowel::Ee => "ee",
            Vowel::Oo => "oo",
            Vowel::Custom => "*",
        };
        write!(f, "{c:?}{ending}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn factory_vowels_match_the_sound_library() {
        for v in Vowel::STANDARD {
            let settings = crate::storage::sounds::get(&format!("Vowel {v:?}"))
                .unwrap()
                .settings;
            let f = settings.formants.unwrap();
            assert_eq!(Vowel::identify(&f.bands), v);
            assert_eq!(Syllable::from_formants(f).apply(f), f);
        }
    }
}
