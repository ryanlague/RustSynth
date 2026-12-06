use crate::{constants, input::InputKind};
use eframe::egui::Key;

pub(crate) enum KeyEvent {
    On { kind: InputKind, id: u8, pitch: u8 },
    Off { kind: InputKind, id: u8 },
}

#[derive(Default)]
pub(crate) struct Keys {
    held: [bool; 18],
    lower_held: [bool; 10],
}

impl Keys {
    pub(crate) fn handle(
        &mut self,
        key: Key,
        pressed: bool,
        repeat: bool,
        shift: bool,
        control: bool,
    ) -> Option<KeyEvent> {
        let lower = match key {
            Key::Z => Some((0, 60)),
            Key::X => Some((1, 62)),
            Key::C => Some((2, 64)),
            Key::V => Some((3, 65)),
            Key::B => Some((4, 67)),
            Key::N => Some((5, 69)),
            Key::M => Some((6, 71)),
            Key::Comma => Some((7, 72)),
            Key::Period => Some((8, 74)),
            Key::Slash => Some((9, 76)),
            _ => None,
        };
        let (kind, id, held) = if let Some((index, pitch)) = lower {
            (InputKind::LowerKeys, pitch, &mut self.lower_held[index])
        } else {
            let id = key_note(key)?;
            (
                InputKind::UpperKeys,
                id,
                &mut self.held[usize::from(id - 60)],
            )
        };
        if pressed && !repeat && !*held {
            *held = true;
            let pitch = match (shift, control) {
                (true, false) => id + constants::SEMITONES_PER_OCTAVE,
                (false, true) => id - constants::SEMITONES_PER_OCTAVE,
                _ => id,
            };
            Some(KeyEvent::On { kind, id, pitch })
        } else if !pressed && *held {
            *held = false;
            Some(KeyEvent::Off { kind, id })
        } else {
            None
        }
    }

    pub(crate) fn clear(&mut self) {
        self.held.fill(false);
        self.lower_held.fill(false);
    }

    pub(crate) fn held_count(&self) -> usize {
        self.held
            .iter()
            .chain(self.lower_held.iter())
            .filter(|&&held| held)
            .count()
    }
}

fn key_note(key: Key) -> Option<u8> {
    Some(match key {
        Key::A => 60,
        Key::W => 61,
        Key::S => 62,
        Key::E => 63,
        Key::D => 64,
        Key::F => 65,
        Key::T => 66,
        Key::G => 67,
        Key::Y => 68,
        Key::H => 69,
        Key::U => 70,
        Key::J => 71,
        Key::K => 72,
        Key::O => 73,
        Key::L => 74,
        Key::P => 75,
        Key::Semicolon => 76,
        Key::Quote => 77,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_mapping_extends_through_slash_and_releases_the_original_key() {
        let mut keys = Keys::default();
        for (key, id) in [(Key::Comma, 72), (Key::Period, 74), (Key::Slash, 76)] {
            assert!(
                matches!(keys.handle(key,true,false,false,false),Some(KeyEvent::On{kind:InputKind::LowerKeys,id:actual,pitch}) if actual==id && pitch==id)
            );
            assert!(
                matches!(keys.handle(key,false,false,true,false),Some(KeyEvent::Off{kind:InputKind::LowerKeys,id:actual}) if actual==id)
            );
        }
        assert!(matches!(
            keys.handle(Key::Slash, true, false, true, false),
            Some(KeyEvent::On {
                kind: InputKind::LowerKeys,
                id: 76,
                pitch: 88
            })
        ));
        assert!(matches!(
            keys.handle(Key::Slash, false, false, false, false),
            Some(KeyEvent::Off {
                kind: InputKind::LowerKeys,
                id: 76
            })
        ));
        assert!(matches!(
            keys.handle(Key::Slash, true, false, false, true),
            Some(KeyEvent::On {
                kind: InputKind::LowerKeys,
                id: 76,
                pitch: 64
            })
        ));
    }

    #[test]
    fn keyboard_regions_are_independent_and_lower_keys_keep_octave_modifiers() {
        let mut keys = Keys::default();
        assert!(matches!(
            keys.handle(Key::A, true, false, false, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 60,
                pitch: 60
            })
        ));
        assert!(matches!(
            keys.handle(Key::Z, true, false, true, false),
            Some(KeyEvent::On {
                kind: InputKind::LowerKeys,
                id: 60,
                pitch: 72
            })
        ));
        assert_eq!(keys.held_count(), 2);
        assert!(matches!(
            keys.handle(Key::Z, false, false, false, true),
            Some(KeyEvent::Off {
                kind: InputKind::LowerKeys,
                id: 60
            })
        ));
        assert_eq!(keys.held_count(), 1);
        keys.clear();
        assert_eq!(keys.held_count(), 0);
        assert!(keys.handle(Key::A, false, false, false, false).is_none());
    }

    #[test]
    fn key_repeat_and_unmatched_releases_are_ignored() {
        let mut keys = Keys::default();
        assert!(matches!(
            keys.handle(Key::A, true, false, false, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 60,
                pitch: 60
            })
        ));
        assert!(keys.handle(Key::A, true, true, false, false).is_none());
        assert!(keys.handle(Key::A, true, false, false, false).is_none());
        assert!(matches!(
            keys.handle(Key::A, false, false, false, false),
            Some(KeyEvent::Off {
                kind: InputKind::UpperKeys,
                id: 60
            })
        ));
        assert!(keys.handle(Key::A, false, false, false, false).is_none());
    }

    #[test]
    fn shift_changes_pitch_but_not_the_key_identity() {
        let mut keys = Keys::default();
        assert!(matches!(
            keys.handle(Key::A, true, false, true, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 60,
                pitch: 72
            })
        ));
        assert!(matches!(
            keys.handle(Key::K, true, false, false, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 72,
                pitch: 72
            })
        ));
        assert_eq!(keys.held_count(), 2);
        assert!(matches!(
            keys.handle(Key::A, false, false, false, false),
            Some(KeyEvent::Off {
                kind: InputKind::UpperKeys,
                id: 60
            })
        ));
        assert_eq!(keys.held_count(), 1);
    }

    #[test]
    fn clearing_keys_allows_a_fresh_press_after_focus_returns() {
        let mut keys = Keys::default();
        keys.handle(Key::H, true, false, true, false);
        keys.clear();
        assert!(matches!(
            keys.handle(Key::H, true, false, false, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 69,
                pitch: 69
            })
        ));
        assert_eq!(key_note(Key::K), Some(72));
        assert_eq!(key_note(Key::Space), None);
    }

    #[test]
    fn extended_keys_and_octave_modifiers_keep_overlapping_pitches_independent() {
        let mut keys = Keys::default();
        assert_eq!(key_note(Key::O), Some(73));
        assert_eq!(key_note(Key::L), Some(74));
        assert_eq!(key_note(Key::P), Some(75));
        assert_eq!(key_note(Key::Semicolon), Some(76));
        assert_eq!(key_note(Key::Quote), Some(77));
        assert!(matches!(
            keys.handle(Key::L, true, false, false, true),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 74,
                pitch: 62
            })
        ));
        assert!(matches!(
            keys.handle(Key::S, true, false, false, false),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 62,
                pitch: 62
            })
        ));
        assert!(matches!(
            keys.handle(Key::L, false, false, false, false),
            Some(KeyEvent::Off {
                kind: InputKind::UpperKeys,
                id: 74
            })
        ));
        assert_eq!(keys.held_count(), 1);
        assert!(matches!(
            keys.handle(Key::Quote, true, false, true, true),
            Some(KeyEvent::On {
                kind: InputKind::UpperKeys,
                id: 77,
                pitch: 77
            })
        ));
    }
}
