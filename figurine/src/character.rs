//! A character can appear more than once in a session.
use crate::player::PlayerPreset;
use rust_synth_engine::instrument_type::Family;
use std::{fmt, str::FromStr};

// Order is part of the handshake: each bird's index determines its wire ID.
const BIRDS: [(&str, PlayerPreset, Family); 8] = [
    ("Robin", PlayerPreset::Strings, Family::Strings),
    ("Wren", PlayerPreset::Marimba, Family::Percussion),
    ("Finch", PlayerPreset::Chiptune, Family::Synths),
    ("Lark", PlayerPreset::Strings, Family::Voices),
    ("Sparrow", PlayerPreset::MusicBox, Family::Keys),
    ("Starling", PlayerPreset::ReedOrgan, Family::Keys),
    ("Oriole", PlayerPreset::Mellow, Family::Voices),
    ("Thrush", PlayerPreset::Mellow, Family::Strings),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Character(u8);

impl Character {
    pub fn for_player(id: u8) -> Self {
        Self((id - 1) % BIRDS.len() as u8)
    }

    pub fn default_preset(self) -> PlayerPreset {
        BIRDS[usize::from(self.0)].1
    }

    pub fn preferred_family(self) -> Family {
        BIRDS[usize::from(self.0)].2
    }

    pub fn wire_id(self) -> u8 {
        self.0 + 1
    }

    pub fn from_wire(id: u8) -> Option<Self> {
        (1..=BIRDS.len() as u8).contains(&id).then(|| Self(id - 1))
    }
}

impl FromStr for Character {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        BIRDS
            .iter()
            .position(|(bird, ..)| bird.eq_ignore_ascii_case(name))
            .map(|i| Self(i as u8))
            .ok_or_else(|| {
                format!(
                    "Unknown character {name:?}. Choose from {}",
                    BIRDS.map(|(name, ..)| name).join(", ")
                )
            })
    }
}

impl fmt::Display for Character {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(BIRDS[usize::from(self.0)].0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct CharacterName {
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
    fn character_catalog_matches_wire_order_and_named_presets() {
        for (index, (name, preset, family)) in BIRDS.iter().enumerate() {
            let character = Character::for_player(index as u8 + 1);
            assert_eq!(character, name.parse().unwrap());
            assert_eq!(character.default_preset(), *preset);
            assert_eq!(character.preferred_family(), *family);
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
