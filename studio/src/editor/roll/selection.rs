use super::*;
use egui::{Key, Modifiers};

#[derive(Default)]
pub(super) struct Selection {
    pub indices: Vec<usize>,
    pub clipboard: Vec<Note>,
    pub insert: f64,
    pub strength: Option<u8>,
    pub rectangle: Option<egui::Pos2>,
}

impl Roll {
    pub(super) fn select(&mut self, i: usize, extend: bool) {
        if !extend {
            self.group.indices.clear();
        }
        if let Some(at) = self.group.indices.iter().position(|n| *n == i) {
            self.group.indices.remove(at);
        } else {
            self.group.indices.push(i);
        }
        self.selected = self.group.indices.last().copied();
    }
    pub(super) fn clear_selection(&mut self) {
        self.group.indices.clear();
        self.selected = None;
        self.drag = None;
        self.group.rectangle = None;
    }
    fn selected_notes(&self, notes: &[Note]) -> Vec<Note> {
        self.group.indices.iter().map(|&i| notes[i]).collect()
    }
    fn paste_notes(
        &mut self,
        notes: &mut Vec<Note>,
        mut source: Vec<Note>,
        at: f64,
        last: f64,
    ) -> Result<(), String> {
        if source.is_empty() {
            return Err("Copy some notes first".into());
        }
        let first = source.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
        for n in &mut source {
            n.start += at - first;
            n.end += at - first;
            if n.end > last + 0.001001 || n.start >= last {
                return Err(
                    "Phrase extends past the end. Increase Beats or move the insertion point."
                        .into(),
                );
            }
            n.end = n.end.min(last);
        }
        if (notes.len() + source.len()) * 2 > config::RECORDING_CAPACITY {
            return Err("Track is full".into());
        }
        self.group.indices = (notes.len()..notes.len() + source.len()).collect();
        self.selected = self.group.indices.last().copied();
        notes.extend(source);
        Ok(())
    }

    pub(super) fn tools(
        &mut self,
        ui: &mut egui::Ui,
        notes: &mut Vec<Note>,
        grid: f64,
        last: f64,
    ) -> Result<bool, String> {
        let mut changed = false;
        let command =
            |key| self.shortcuts && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        let all = command(Key::A);
        let duplicate = command(Key::D);
        let copy = command(Key::C)
            || self.shortcuts
                && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        let paste = command(Key::V)
            || self.shortcuts
                && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        let delete = self.shortcuts
            && ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Delete)
                    || i.consume_key(Modifiers::NONE, Key::Backspace)
            });
        if self.shortcuts && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.clear_selection();
        }
        let quantize = self.shortcuts && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Q));
        ui.horizontal_wrapped(|ui| -> Result<(), String> {
            if ui.small_button("Select all").clicked() || all {
                self.group.indices = (0..notes.len()).collect();
                self.selected = self.group.indices.last().copied();
            }
            let count = self.group.indices.len();
            ui.weak(format!("{count} selected"));
            if (ui
                .add_enabled(count > 0, egui::Button::new("Copy"))
                .clicked()
                || copy)
                && count > 0
            {
                self.group.clipboard = self.selected_notes(notes);
            }
            ui.label("At");
            ui.add(
                egui::DragValue::new(&mut self.group.insert)
                    .speed(grid)
                    .range(0.0..=last),
            );
            let paste = ui
                .add_enabled(!self.group.clipboard.is_empty(), egui::Button::new("Paste"))
                .clicked()
                || paste;
            let duplicate = ui
                .add_enabled(count > 0, egui::Button::new("Duplicate"))
                .clicked()
                || duplicate;
            let remove = ui
                .add_enabled(count > 0, egui::Button::new("Delete"))
                .clicked()
                || delete;
            if paste {
                self.paste_notes(notes, self.group.clipboard.clone(), self.group.insert, last)?;
                changed = true;
            } else if duplicate && count > 0 {
                let phrase = self.selected_notes(notes);
                let end = phrase.iter().map(|n| n.end).fold(0., f64::max);
                self.paste_notes(notes, phrase, ((end / grid) - 1e-8).ceil() * grid, last)?;
                changed = true;
            } else if remove && count > 0 {
                self.delete_selection(notes);
                changed = true;
            }
            Ok(())
        })
        .inner?;
        ui.horizontal_wrapped(|ui| {
            let strength = self.group.strength.get_or_insert(100);
            ui.add(
                egui::Slider::new(strength, 0..=100)
                    .text("Strength")
                    .suffix("%"),
            );
            let selected = !self.group.indices.is_empty();
            if ui
                .button(if selected {
                    "Quantize selection"
                } else {
                    "Quantize track"
                })
                .clicked()
                || quantize
            {
                let amount = f64::from(*strength) / 100.;
                for (i, n) in notes.iter_mut().enumerate() {
                    if selected && !self.group.indices.contains(&i) {
                        continue;
                    }
                    let start = snap(n.start, grid).min((last + 0.001 - grid).max(0.));
                    let end = snap(n.end, grid).max(start + grid).min(last);
                    n.start += (start - n.start) * amount;
                    n.end += (end - n.end) * amount;
                }
                changed = true;
            }
        });
        Ok(changed)
    }
    pub(super) fn delete_selection(&mut self, notes: &mut Vec<Note>) {
        self.group.indices.sort_unstable();
        for &i in self.group.indices.iter().rev() {
            notes.remove(i);
        }
        self.clear_selection();
    }
    pub(super) fn drag_notes(
        &self,
        notes: &mut [Note],
        original: &[Note],
        resize: bool,
        (shift, rows): (f64, i32),
        keys: &[u8],
        last: f64,
    ) {
        let mut delta = shift;
        let mut dy = rows;
        for n in original {
            let min = if resize {
                n.start + 0.001 - n.end
            } else {
                -n.start
            };
            delta = delta.clamp(min.min(0.), (last - n.end).max(0.));
            if let Some(r) = keys.iter().position(|k| *k == n.pitch) {
                dy = dy.clamp(-(r as i32), (keys.len() - 1 - r) as i32);
            }
        }
        for (&i, old) in self.group.indices.iter().zip(original) {
            let n = &mut notes[i];
            n.end = (old.end + delta).min(last);
            if !resize {
                n.start = (old.start + delta).max(0.);
                if let Some(r) = keys.iter().position(|k| *k == old.pitch) {
                    n.pitch = keys[(r as i32 + dy) as usize];
                }
            }
        }
    }
}

#[test]
fn moving_and_pasting_a_phrase_preserves_intervals_and_velocity() {
    let mut roll = Roll::default();
    let first = Note {
        id: 1,
        pitch: 60,
        velocity: Velocity::new(81).unwrap(),
        start: 0.,
        end: 0.5,
    };
    let original = vec![
        first,
        Note {
            pitch: 62,
            start: 1.,
            end: 1.75,
            ..first
        },
    ];
    let mut notes = original.clone();
    roll.select(0, false);
    roll.select(1, true);
    roll.drag_notes(&mut notes, &original, false, (1., 2), &[60, 61, 62, 63], 4.);
    assert_eq!((notes[0].pitch, notes[1].pitch), (61, 63));
    assert_eq!(notes[1].start, 2.);
    roll.drag_notes(&mut notes, &original, true, (0.25, 1), &[60, 61, 62], 4.);
    assert_eq!((notes[0].end, notes[1].end), (0.75, 2.));
    assert!(
        roll.paste_notes(&mut notes, original.clone(), 3., 4.)
            .is_err()
    );
    assert_eq!(notes.len(), 2);
    roll.paste_notes(&mut notes, original, 2., 4.).unwrap();
    assert_eq!(notes[3].velocity, first.velocity);
    assert_eq!(notes[3].start, 3.);
    roll.delete_selection(&mut notes);
    assert_eq!(notes.len(), 2);
}
