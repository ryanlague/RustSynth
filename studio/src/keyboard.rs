use crate::{constants, input::InputKind};
use eframe::egui::Key;

#[derive(Clone, Copy)]
pub(crate) enum KeyEvent {
    On { kind: InputKind, id: u8, pitch: u8 },
    Off { kind: InputKind, id: u8 },
}

#[derive(Default)]
pub(crate) struct Keys {
    // Preserve key-down order and shifted pitches for monophonic handoffs.
    held: Vec<(InputKind, u8, u8)>,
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
            Key::Z => Some(60),
            Key::X => Some(62),
            Key::C => Some(64),
            Key::V => Some(65),
            Key::B => Some(67),
            Key::N => Some(69),
            Key::M => Some(71),
            Key::Comma => Some(72),
            Key::Period => Some(74),
            Key::Slash => Some(76),
            _ => None,
        };
        let (kind, id) = match lower {
            Some(pitch) => (InputKind::LowerKeys, pitch),
            None => (InputKind::UpperKeys, key_note(key)?),
        };
        let index = self.held.iter().position(|&(k, i, _)| (kind, id) == (k, i));
        if pressed && !repeat && index.is_none() {
            let pitch = match (shift, control) {
                (true, false) => id + constants::SEMITONES_PER_OCTAVE,
                (false, true) => id - constants::SEMITONES_PER_OCTAVE,
                _ => id,
            };
            self.held.push((kind, id, pitch));
            Some(KeyEvent::On { kind, id, pitch })
        } else if !pressed {
            self.held.remove(index?);
            Some(KeyEvent::Off { kind, id })
        } else {
            None
        }
    }

    pub(crate) fn presses(&self) -> impl Iterator<Item = KeyEvent> + '_ {
        self.held
            .iter()
            .map(|&(kind, id, pitch)| KeyEvent::On { kind, id, pitch })
    }

    pub(crate) fn piano(&self, ui: &mut eframe::egui::Ui) {
        use eframe::egui::{Color32, Rect, Sense, vec2};
        // The hardware rows cover C3 through F6 with octave modifiers.
        let width = ui.available_width().clamp(130., 480.);
        let (area, response) = ui.allocate_exact_size(vec2(width, 22.), Sense::hover());
        let key_width = area.width() / 25.;
        let painter = ui.painter_at(area);
        let accent = crate::theme::LEVEL;
        for black in [false, true] {
            let mut white = 0;
            for pitch in 48..=89 {
                let sharp = matches!(pitch % 12, 1 | 3 | 6 | 8 | 10);
                let x = area.left() + white as f32 * key_width;
                if !sharp {
                    white += 1;
                }
                if sharp != black {
                    continue;
                }
                let (rect, fill) = if sharp {
                    (
                        Rect::from_min_size(
                            eframe::egui::pos2(x - key_width * 0.31, area.top()),
                            vec2(key_width * 0.62, 13.),
                        ),
                        Color32::from_rgb(20, 27, 33),
                    )
                } else {
                    (
                        Rect::from_min_size(
                            eframe::egui::pos2(x, area.top()),
                            vec2(key_width - 1., area.height()),
                        ),
                        Color32::from_rgb(211, 221, 224),
                    )
                };
                painter.rect_filled(rect, 1., if self.down(pitch) { accent } else { fill });
                if pitch == 60 {
                    painter.circle_filled(
                        rect.center_bottom() - vec2(0., 4.),
                        1.7,
                        Color32::DARK_GRAY,
                    );
                }
            }
        }
        response.on_hover_text("Middle C is marked. Shift raises an octave and Ctrl lowers it.");
    }

    pub(crate) fn clear(&mut self) {
        self.held.clear();
    }

    pub(crate) fn held_count(&self) -> usize {
        self.held.len()
    }
    pub(crate) fn down(&self, pitch: u8) -> bool {
        self.held.iter().any(|&(_, _, p)| p == pitch)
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
        assert!(keys.down(60));
        assert!(!keys.down(72));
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
        assert!(keys.down(72));
        assert!(!keys.down(60));
        keys.handle(Key::K, false, false, false, false);
        assert!(!keys.down(72));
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
