//! A character can appear more than once in a session.
use rust_synth_engine::{
    instrument_set::{DrumKit, InstrumentSet, PitchedPreset, PitchedVoice},
    instrument_type::Family,
    synth::VoiceMode,
};
use std::{fmt, str::FromStr};

use PitchedPreset::{Chiptune, Marimba, Mellow, MusicBox, Piano, ReedOrgan, Strings};
use VoiceMode::{Legato, Monophonic, Polyphonic};

struct CharacterDefaults {
    name: &'static str,
    family: Family,
    instruments: InstrumentSet,
}

impl CharacterDefaults {
    const fn new(
        name: &'static str,
        family: Family,
        lead: PitchedVoice,
        chordal: PitchedVoice,
        bass: PitchedVoice,
        drums: DrumKit,
    ) -> Self {
        Self {
            name,
            family,
            instruments: InstrumentSet {
                lead,
                chordal,
                bass,
                drums,
            },
        }
    }
}

// Array order determines the wire IDs.
const BIRDS: [CharacterDefaults; 9] = [
    CharacterDefaults::new(
        "Robin",
        Family::Strings,
        PitchedVoice::new(Strings, Legato),
        PitchedVoice::new(Strings, Polyphonic),
        PitchedVoice::new(Mellow, Monophonic),
        DrumKit::Room,
    ),
    CharacterDefaults::new(
        "Wren",
        Family::Percussion,
        PitchedVoice::new(Marimba, Monophonic),
        PitchedVoice::new(Marimba, Polyphonic),
        PitchedVoice::new(Mellow, Monophonic),
        DrumKit::Mallet,
    ),
    CharacterDefaults::new(
        "Finch",
        Family::Synths,
        PitchedVoice::new(Chiptune, Legato),
        PitchedVoice::new(Chiptune, Polyphonic),
        PitchedVoice::new(Chiptune, Monophonic),
        DrumKit::Chiptune,
    ),
    CharacterDefaults::new(
        "Lark",
        Family::Voices,
        PitchedVoice::new(Strings, Legato),
        PitchedVoice::new(Mellow, Polyphonic),
        PitchedVoice::new(Strings, Monophonic),
        DrumKit::Room,
    ),
    CharacterDefaults::new(
        "Sparrow",
        Family::Keys,
        PitchedVoice::new(MusicBox, Monophonic),
        PitchedVoice::new(MusicBox, Polyphonic),
        PitchedVoice::new(Marimba, Monophonic),
        DrumKit::Toy,
    ),
    CharacterDefaults::new(
        "Starling",
        Family::Keys,
        PitchedVoice::new(ReedOrgan, Legato),
        PitchedVoice::new(ReedOrgan, Polyphonic),
        PitchedVoice::new(ReedOrgan, Monophonic),
        DrumKit::Tight,
    ),
    CharacterDefaults::new(
        "Oriole",
        Family::Voices,
        PitchedVoice::new(Mellow, Legato),
        PitchedVoice::new(Strings, Polyphonic),
        PitchedVoice::new(Mellow, Monophonic),
        DrumKit::Soft,
    ),
    CharacterDefaults::new(
        "Thrush",
        Family::Strings,
        PitchedVoice::new(Mellow, Monophonic),
        PitchedVoice::new(Strings, Polyphonic),
        PitchedVoice::new(Mellow, Monophonic),
        DrumKit::Soft,
    ),
    CharacterDefaults::new(
        "Linnet",
        Family::Keys,
        PitchedVoice::new(Piano, Polyphonic),
        PitchedVoice::new(Piano, Polyphonic),
        PitchedVoice::new(Piano, Polyphonic),
        DrumKit::Acoustic,
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Character(u8);

impl Character {
    pub fn names() -> String {
        Self::all()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn all() -> impl Iterator<Item = Self> {
        (1..=u8::MAX).filter_map(Self::from_wire)
    }

    pub fn instruments(self) -> InstrumentSet {
        if let Some(p) = crate::profiles::find(self.wire_id()) {
            return p.instruments;
        }
        BIRDS[usize::from(self.0)].instruments
    }

    pub fn preferred_family(self) -> Family {
        if let Some(p) = crate::profiles::find(self.wire_id()) {
            return p.family;
        }
        BIRDS[usize::from(self.0)].family
    }

    pub fn wire_id(self) -> u8 {
        self.0 + 1
    }

    pub fn from_wire(id: u8) -> Option<Self> {
        ((1..=BIRDS.len() as u8).contains(&id) || crate::profiles::find(id).is_some())
            .then(|| Self(id - 1))
    }
}

impl FromStr for Character {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        Self::all()
            .find(|bird| bird.to_string().eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("Unknown character {name:?}. Choose from {}", Self::names()))
    }
}

impl fmt::Display for Character {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(p) = crate::profiles::find(self.wire_id()) {
            return f.write_str(&p.name);
        }
        f.write_str(BIRDS[usize::from(self.0)].name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CharacterName {
    pub character: Character,
    pub number: u8,
}

impl CharacterName {
    pub fn available(character: Character, used: impl Iterator<Item = Self>) -> Self {
        let mut taken = [false; 256];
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
        use rust_synth_engine::{
            instrument_type::TrackRole, presets::InstrumentKind, synth::Synth,
        };

        let thrush: Character = "Thrush".parse().unwrap();
        let rate = 48_000;
        for (kind, role, hz) in [
            (InstrumentKind::Lead, TrackRole::Lead, 440.0),
            (InstrumentKind::Bass, TrackRole::Bass, 110.0),
        ] {
            let sound = thrush.instruments().sound(kind, role);
            assert_eq!(sound.mode, Monophonic);
            let mut synth = Synth::new(1, sound.waveform, sound.mode);
            synth.set_envelope(sound.env);
            synth.note_on(1, hz, 1.0, 1.0, rate);
            for _ in 0..rate / 10 {
                synth.next_sample(rate);
            }
            synth.note_off(1, 1.0, rate);
            for _ in 0..rate / 50 {
                synth.next_sample(rate);
            }
            let before = synth.next_sample(rate);
            synth.note_on(2, hz * 1.5, 1.0, 1.0, rate);
            let jump = (synth.next_sample(rate) - before).abs();
            // Even a full-scale 440 Hz sine moves less than 0.06 per sample here.
            assert!(before.abs() > 0.1, "expected an audible {role:?} tail");
            assert!(jump < 0.07, "{role:?} jumped by {jump}");
        }
    }

    #[test]
    fn rejects_unknown_character_ids() {
        assert!(Character::from_wire(0).is_none());
        assert!(Character::from_wire(u8::MAX).is_none());
    }

    #[test]
    fn character_catalog_matches_wire_order_and_named_presets() {
        for (index, defaults) in BIRDS.iter().enumerate() {
            let character = Character::from_wire(index as u8 + 1).unwrap();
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
