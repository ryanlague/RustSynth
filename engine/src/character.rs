//! A character can appear more than once in a session.
use crate::storage::characters as profiles;
use crate::{instrument_set::InstrumentSet, instrument_type::Family};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Character(u8);
impl Character {
    pub fn names() -> String {
        profiles::catalog()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn with_profile<T>(self, read: impl FnOnce(&profiles::Profile) -> T) -> T {
        profiles::lookup(self.0, read).expect("registered character")
    }

    pub fn songs(self) -> Vec<String> {
        self.with_profile(|p| p.songs.clone())
    }

    pub fn first_song(self) -> Result<String, String> {
        self.with_profile(|p| p.songs.first().cloned())
            .ok_or_else(|| format!("{self} owns no songs. Assign a song or use --unrestricted."))
    }

    pub fn owns_song(self, song: &str) -> bool {
        self.with_profile(|p| p.songs.iter().any(|s| s == song))
    }

    pub fn require_song(self, song: &str) -> Result<(), String> {
        if !self.owns_song(song) {
            return Err(format!(
                "{self} does not own {song:?}. Choose from {} or use --unrestricted.",
                self.songs().join(", ")
            ));
        }
        Ok(())
    }

    pub fn instruments(self) -> InstrumentSet {
        self.with_profile(|p| p.instruments)
    }
    pub fn preferred_family(self) -> Family {
        self.with_profile(|p| p.family)
    }
    pub fn wire_id(self) -> u8 {
        self.0
    }
    pub fn from_wire(id: u8) -> Option<Self> {
        profiles::lookup(id, |_| Self(id))
    }
}
impl FromStr for Character {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        profiles::catalog()
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .map(|p| Self(p.id))
            .ok_or_else(|| format!("Unknown character {name:?}. Choose from {}", Self::names()))
    }
}
impl fmt::Display for Character {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.with_profile(|p| f.write_str(&p.name))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CharacterName {
    pub character: Character,
    pub number: u8,
}

impl CharacterName {
    pub fn available(character: Character, used: impl Iterator<Item = Self>) -> Self {
        let mut taken = [false; u8::MAX as usize + 1];
        for name in used.filter(|name| name.character == character) {
            taken[usize::from(name.number)] = true;
        }
        let number = (1..=u8::MAX)
            .find(|&n| !taken[usize::from(n)])
            .expect("a player ID is available");
        Self { character, number }
    }
}

impl fmt::Display for CharacterName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.character)?;
        if self.number > 1 {
            write!(f, " {}", self.number)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thrush_retriggers_monophonic_lead_and_bass_smoothly() {
        use crate::{
            instrument_type::TrackRole,
            presets::InstrumentKind,
            synth::{Synth, VoiceMode::Monophonic},
        };

        let thrush: Character = "Thrush".parse().unwrap();
        let rate = 48_000;
        for (kind, role, hz) in [
            (InstrumentKind::Lead, TrackRole::Lead, 440.0),
            (InstrumentKind::Bass, TrackRole::Bass, 110.0),
        ] {
            let sound = thrush.instruments().sound(kind, role);
            assert_eq!(sound.mode, Monophonic);
            let mut synth = Synth::new(1, sound.oscillators, sound.mode);
            synth.set_envelope(sound.env);
            synth.set_tone(sound.filter, sound.body_resonance, sound.formants);
            synth.note_on(1, hz, 1.0, 1.0, rate);
            for _ in 0..rate / 10 {
                synth.next_sample(rate);
            }
            synth.note_off(1, 1.0, rate);
            // A ringing voice can cross zero exactly at the handoff. Check the
            // preceding 10 ms for audible output, then measure the single sample jump.
            for _ in 0..rate / 100 {
                synth.next_sample(rate);
            }
            let tail_peak = (0..rate / 100)
                .map(|_| synth.next_sample(rate).abs())
                .fold(0.0_f64, f64::max);
            let before = synth.next_sample(rate);
            synth.note_on(2, hz * 1.5, 1.0, 1.0, rate);
            let jump = (synth.next_sample(rate) - before).abs();
            // Even a full-scale 440 Hz sine moves less than 0.06 per sample here.
            assert!(tail_peak > 0.1, "expected an audible {role:?} tail");
            assert!(jump < 0.07, "{role:?} jumped by {jump}");
        }
    }

    #[test]
    fn rejects_unknown_character_ids() {
        assert!(Character::from_wire(0).is_none());
    }

    #[test]
    fn character_catalog_matches_wire_order_and_named_presets() {
        for defaults in profiles::catalog().iter() {
            let character = Character::from_wire(defaults.id).unwrap();
            assert_eq!(character, defaults.name.parse().unwrap());
            assert_eq!(character.instruments(), defaults.instruments);
            assert_eq!(character.preferred_family(), defaults.family);
        }
    }

    #[test]
    fn copies_get_available_numbers_within_their_own_character() {
        let wren = "wren".parse().unwrap();
        let first = CharacterName::available(wren, [].into_iter());
        let second = CharacterName::available(wren, [first].into_iter());
        assert_eq!(first.to_string(), "Wren");
        assert_eq!(second.to_string(), "Wren 2");
        assert_eq!(
            CharacterName::available(wren, [second].into_iter()).to_string(),
            "Wren"
        );
        assert_eq!(
            CharacterName::available("Robin".parse().unwrap(), [first, second].into_iter())
                .to_string(),
            "Robin"
        );
    }
}
