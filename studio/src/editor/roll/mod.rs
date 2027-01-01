//! Piano roll with beat-based editing. IDs pair presses and releases, independent of pitch.
mod selection;
use super::*;
use crate::looper::{
    LoopNoteEvent::{Off, On},
    RecordedEvent,
};
use egui::{Color32, Rect, pos2, vec2};
use engine::constants::{MIDI_MAX_PITCH, SEMITONES_PER_OCTAVE};
use engine::tempo::{TempoChange, TimeSignature};

// The pitched roll shows two octaves, including both end rows.
const VISIBLE_KEYS: u8 = 2 * SEMITONES_PER_OCTAVE;
const MAX_LOW_KEY: u8 = MIDI_MAX_PITCH - (VISIBLE_KEYS - 1);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Note {
    id: u8,
    pitch: u8,
    velocity: Velocity,
    start: f64,
    end: f64,
}
fn notes(track: &SongTrack) -> Vec<Note> {
    let mut held = [None; config::NOTE_ID_COUNT];
    let mut out = Vec::new();
    for event in &track.events {
        let beat = event.position_beats;
        match event.event {
            On {
                id,
                pitch,
                velocity,
            } => {
                held[id as usize] = Some(out.len());
                out.push(Note {
                    id,
                    pitch,
                    velocity,
                    start: beat,
                    end: beat,
                });
            }
            Off { id } => {
                if let Some(i) = held[id as usize].take() {
                    out[i].end = beat;
                }
            }
        }
    }
    out
}

// Reuse the original ID whenever possible, including when notes cross.
fn commit(track: &mut SongTrack, notes: &mut [Note], beats: u32) -> Result<(), String> {
    if notes.len() * 2 > config::RECORDING_CAPACITY {
        return Err("Track is full".into());
    }
    let mut free_at = [0.0; config::NOTE_ID_COUNT];
    let mut order: Vec<_> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| notes[a].start.total_cmp(&notes[b].start));
    let mut events = Vec::with_capacity(notes.len() * 2);
    for i in order {
        let n = &mut notes[i];
        if free_at[n.id as usize] > n.start {
            n.id = free_at
                .iter()
                .position(|t| *t <= n.start)
                .ok_or("All 256 note IDs are in use at this beat")? as u8;
        }
        free_at[n.id as usize] = n.end;
        events.push(RecordedEvent {
            position_beats: n.start,
            event: On {
                id: n.id,
                pitch: n.pitch,
                velocity: n.velocity,
            },
        });
        events.push(RecordedEvent {
            position_beats: n.end,
            event: Off { id: n.id },
        });
    }
    events.sort_by(|a, b| a.position_beats.total_cmp(&b.position_beats));
    let original = std::mem::replace(&mut track.events, events);
    if let Err(error) = track.validate(beats) {
        track.events = original;
        return Err(error);
    }
    Ok(())
}
fn velocity_color(velocity: Velocity) -> Color32 {
    const COLORS: [Color32; 4] = [
        Color32::from_rgb(100, 145, 242),
        ACCENT,
        GOLD,
        Color32::from_rgb(255, 107, 98),
    ];
    let last = COLORS.len() - 1;
    let position = f32::from(velocity.value() - 1) / f32::from(Velocity::MAX - 1) * last as f32;
    let i = (position as usize).min(last - 1);
    COLORS[i].lerp_to_gamma(COLORS[i + 1], position - i as f32)
}

fn paint_velocity(p: &egui::Painter, rect: Rect, velocity: Velocity, selected: bool) {
    p.rect_filled(rect, 2., velocity_color(velocity));
    if selected {
        p.rect_stroke(rect, 2., (1.5, Color32::WHITE), egui::StrokeKind::Middle);
    }
}

fn snap(value: f64, grid: f64) -> f64 {
    (value / grid).round() * grid
}
fn move_to(n: &mut Note, beat: f64, last: f64) {
    let duration = (n.end - n.start).clamp(0.001, last);
    n.start = beat.clamp(0.0, last - duration);
    n.end = (n.start + duration).min(last);
}
struct GridView<'a> {
    meter: TimeSignature,
    map: &'a [crate::instrument::DrumRange],
    playhead: Option<f64>,
    span: u32,
    left: f64,
    g: f64,
    last: f64,
}
#[derive(Default)]
pub(super) struct Roll {
    pub(super) shortcuts: bool,
    selected: Option<usize>,
    group: selection::Selection,
    drag: Option<(Vec<Note>, bool)>,
    grid: usize,
    origin: u32,
    manual_scroll: bool,
    low: u8,
    span: u32,
    tempo_beat: f64,
}
impl Roll {
    fn follow_playhead(&mut self, playhead: Option<f64>, beats: u32) {
        self.origin = self.origin.min(beats - 1);
        if self.manual_scroll || self.drag.is_some() || self.group.rectangle.is_some() {
            return;
        }
        if let Some(beat) = playhead {
            let beat = (beat as u32).min(beats - 1);
            let width = self.span.max(1);
            self.origin = beat / width * width;
        }
    }

    pub fn focus(&mut self, t: &SongTrack) {
        let first = notes(t).first().copied();
        if self.tempo_beat == 0.0 {
            self.tempo_beat = 4.0;
        }
        self.low = first.map_or(48, |n| n.pitch.saturating_sub(10).min(MAX_LOW_KEY));
        if self.span == 0 {
            self.span = 8;
        }
        self.origin = first.map_or(0, |n| n.start as u32 / self.span * self.span);
        self.clear_selection();
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &mut Song,
        idx: usize,
        playhead: Option<f64>,
        action: &mut Action,
    ) -> Result<(), String> {
        if let Some(stem) = &song.tracks[idx].audio {
            ui.heading("Recorded audio");
            ui.label(format!(
                "{} · Beat zero at {:.3} s",
                stem.file, stem.beat_zero_sec
            ));
            ui.weak(
                "The recording follows the song clock. Select a synth track to edit its notes.",
            );
            let fraction = playhead.unwrap_or_default() / f64::from(song.settings.beats);
            ui.add(egui::ProgressBar::new(fraction as f32).show_percentage());
            return Ok(());
        }
        let beats = song.settings.beats;
        let last = f64::from(beats) - 0.001;
        let slot = song
            .instruments
            .iter()
            .find(|i| i.id == song.tracks[idx].instrument_id)
            .ok_or("Select a valid instrument")?;
        let map = &slot.drum_map;
        let track = &mut song.tracks[idx];
        let mut ns = notes(track);
        let mut changed = false;
        if self.group.indices.iter().any(|&i| i >= ns.len()) {
            self.clear_selection();
        }
        ui.separator();
        let grids = [
            ("1/16", 0.25),
            ("1/8", 0.5),
            ("1/4", 1.),
            ("1/32", 0.125),
            ("Triplet", 1. / 3.),
        ];
        ui.horizontal_wrapped(|ui| {
            ui.label("Snap");
            for (i, (label, _)) in grids.iter().enumerate() {
                ui.selectable_value(&mut self.grid, i, *label);
            }
            ui.weak(format!("{} notes", ns.len()));
        });
        let g = grids[self.grid].1;
        changed |= self.tools(ui, &mut ns, g, last)?;
        self.follow_playhead(playhead, beats);
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(!self.manual_scroll, "Follow")
                .on_hover_text(
                    "Page through the song during playback. Browsing manually turns Follow off.",
                )
                .clicked()
            {
                self.manual_scroll = !self.manual_scroll;
            }
            let previous_origin = self.origin;
            if ui.button("◀").clicked() {
                self.origin = self.origin.saturating_sub(self.span);
            }
            ui.label("First beat");
            ui.add(egui::DragValue::new(&mut self.origin).range(0..=beats - 1));
            if ui.button("▶").clicked() {
                self.origin = (self.origin + self.span).min(beats - 1);
            }
            if self.origin != previous_origin && playhead.is_some() {
                self.manual_scroll = true;
            }
            for width in [4, 8, 16] {
                ui.selectable_value(&mut self.span, width, format!("{width} beats"));
            }
            ui.label("Lowest key");
            ui.add(egui::DragValue::new(&mut self.low).range(0..=MAX_LOW_KEY));
            if ui.button("Fit pitch").clicked() {
                self.focus(track);
            }
        });
        self.follow_playhead(playhead, beats);
        let left = f64::from(self.origin);
        let span = self.span.max(1).min(beats - self.origin);
        let view = GridView {
            meter: song.time_signature,
            map,
            playhead,
            span,
            left,
            g,
            last,
        };
        let (grid_changed, mut audition, remove) = self.grid_ui(ui, &mut ns, view);
        changed |= grid_changed;
        ui.weak("Click to add · drag empty space to select · Shift-click to toggle · drag edge to resize · click ruler to set paste beat");
        if let Some(i) = self.selected
            && self.group.indices.len() == 1
        {
            let n = &mut ns[i];
            ui.horizontal_wrapped(|ui| {
                ui.strong(pitch_name(n.pitch));
                ui.label("Pitch");
                changed |= ui
                    .add(egui::DragValue::new(&mut n.pitch).range(0..=MIDI_MAX_PITCH))
                    .changed();
                ui.label("Beat");
                let mut start = n.start;
                if ui
                    .add(
                        egui::DragValue::new(&mut start)
                            .speed(0.01)
                            .range(0.0..=last),
                    )
                    .changed()
                {
                    move_to(n, start, last);
                    changed = true;
                }
                ui.label("Length");
                let mut len = n.end - n.start;
                if ui
                    .add(
                        egui::DragValue::new(&mut len)
                            .speed(0.01)
                            .range(0.001..=(last - n.start).max(0.001)),
                    )
                    .changed()
                {
                    n.end = (n.start + len).min(last);
                    changed = true;
                }
                ui.label("Velocity");
                let mut value = n.velocity.value();
                if ui
                    .add(egui::DragValue::new(&mut value).range(1..=Velocity::MAX))
                    .changed()
                {
                    n.velocity = Velocity::new(value).unwrap();
                    changed = true;
                }
                if ui.button("Hear").clicked() {
                    audition = Some((n.pitch, n.velocity));
                }
                if ui.small_button("Clear selection").clicked() {
                    self.clear_selection();
                }
            });
        }
        if remove {
            self.delete_selection(&mut ns);
            changed = true;
        }
        if changed {
            if !map.is_empty()
                && ns
                    .iter()
                    .any(|n| !map.iter().any(|r| (r.first..=r.last).contains(&n.pitch)))
            {
                self.clear_selection();
                return Err("This drum kit does not map one of the selected pitches".into());
            }
            if let Err(error) = commit(track, &mut ns, beats) {
                self.clear_selection();
                return Err(error);
            }
            // Commit orders note-ons by start time. Keep the same selection even across crossings.
            let mut order: Vec<_> = (0..ns.len()).collect();
            order.sort_by(|&a, &b| ns[a].start.total_cmp(&ns[b].start));
            let mut remap = vec![0; ns.len()];
            for (new, old) in order.into_iter().enumerate() {
                remap[old] = new;
            }
            for i in &mut self.group.indices {
                *i = remap[*i];
            }
            self.selected = self.group.indices.last().copied();
        }
        if let Some((pitch, velocity)) = audition {
            *action = Action::Key(track.instrument_id, pitch, velocity);
        }
        Ok(())
    }

    fn grid_ui(
        &mut self,
        ui: &mut egui::Ui,
        ns: &mut Vec<Note>,
        view: GridView<'_>,
    ) -> (bool, Option<(u8, Velocity)>, bool) {
        let GridView {
            meter,
            map,
            playhead,
            span,
            left,
            g,
            last,
        } = view;
        let mut changed = false;
        let keys: Vec<_> = if map.is_empty() {
            (self.low..=self.low + (VISIBLE_KEYS - 1)).rev().collect()
        } else {
            (0..=MIDI_MAX_PITCH)
                .rev()
                .filter(|p| map.iter().any(|r| (r.first..=r.last).contains(p)))
                .collect()
        };
        let row = if map.is_empty() { 16.0 } else { 26.0 };
        let mut audition = None;
        let mut remove = false;
        let gutter = if map.is_empty() { 78. } else { 120. };
        egui::ScrollArea::vertical()
            .id_salt("keys")
            .max_height(415.)
            .show(ui, |ui| {
                let (rect, response) = ui.allocate_exact_size(
                    vec2(
                        ui.available_width().max(380.),
                        row * keys.len() as f32 + 23.,
                    ),
                    egui::Sense::click_and_drag(),
                );
                let p = ui.painter_at(rect);
                let x0 = rect.left() + gutter;
                let y0 = rect.top() + 23.;
                let bw = (rect.right() - x0) / span as f32;
                let x = |b: f64| x0 + ((b - left) as f32) * bw;
                let y = |r: usize| y0 + row * r as f32;
                p.rect_filled(rect, 5., Color32::from_rgb(21, 25, 31));
                for (i, &pitch) in keys.iter().enumerate() {
                    let lane = Rect::from_min_max(
                        pos2(rect.left(), y(i)),
                        pos2(rect.right(), y(i + 1) - 1.),
                    );
                    let black = matches!(pitch % SEMITONES_PER_OCTAVE, 1 | 3 | 6 | 8 | 10);
                    p.rect_filled(lane, 0., Color32::from_gray(if black { 28 } else { 39 }));
                    let label = map
                        .iter()
                        .find(|r| (r.first..=r.last).contains(&pitch))
                        .map_or_else(
                            || pitch_name(pitch),
                            |r| format!("{} {}", pitch, r.kind.preset().name),
                        );
                    p.text(
                        lane.left_center() + vec2(5., 0.),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::monospace(11.),
                        if pitch % SEMITONES_PER_OCTAVE == 0 {
                            ACCENT
                        } else {
                            Color32::LIGHT_GRAY
                        },
                    );
                }
                let divisions = (1. / g).round() as u32;
                for tick in 0..=span * divisions {
                    let beat = left + f64::from(tick) * g;
                    let shade = if tick % divisions == 0 { 73 } else { 48 };
                    p.vline(x(beat), y0..=rect.bottom(), (1., Color32::from_gray(shade)));
                }
                let unit = meter.unit();
                let mut last_label = x0 - 100.;
                let right = left + f64::from(span);
                for index in (left / unit).ceil() as u32..(right / unit).ceil() as u32 {
                    let beat = f64::from(index) * unit;
                    let bar = meter.downbeat(index);
                    let px = x(beat);
                    if bar {
                        p.vline(px, rect.y_range(), (1.6, ACCENT.gamma_multiply(0.7)));
                    } else {
                        p.vline(px, y0..=rect.bottom(), (1., Color32::from_gray(77)));
                    }
                    let label = if bar && px - last_label >= 46. {
                        format!("Bar {}", meter.bar(beat))
                    } else if beat == 0.
                        && meter.pickup > 0
                        && f64::from(meter.pickup) * unit * f64::from(bw) > 48.
                    {
                        "Pickup".into()
                    } else if !bar && px - last_label >= 46. && unit * f64::from(bw) >= 38. {
                        beat.to_string()
                    } else {
                        continue;
                    };
                    p.text(
                        pos2(px + 4., rect.top() + 4.),
                        egui::Align2::LEFT_TOP,
                        label,
                        egui::FontId::monospace(11.),
                        if bar { ACCENT } else { Color32::LIGHT_GRAY },
                    );
                    last_label = px;
                }
                let pos = response.interact_pointer_pos();
                let hit_pos = if response.drag_started() {
                    ui.input(|i| i.pointer.press_origin())
                } else {
                    pos
                };
                let hover = response.hover_pos();
                let mut hovered_note = None;
                let mut hit = None;
                let mut boxed = Vec::new();
                let area = self
                    .group
                    .rectangle
                    .zip(pos)
                    .map(|(start, end)| Rect::from_two_pos(start, end));
                for (i, n) in ns.iter().enumerate() {
                    if n.end <= left || n.start >= left + f64::from(span) {
                        continue;
                    }
                    let Some(r) = keys.iter().position(|k| *k == n.pitch) else {
                        continue;
                    };
                    let start = x(n.start).max(x0);
                    let end = x(n.end).max(start + 4.).min(rect.right());
                    let block = Rect::from_min_max(
                        pos2(start + 0.5, y(r) + 1.),
                        pos2(end - 0.5, y(r + 1) - 2.),
                    );
                    if area.is_some_and(|a| a.intersects(block)) {
                        boxed.push(i);
                    }
                    paint_velocity(&p, block, n.velocity, self.group.indices.contains(&i));
                    if hover.is_some_and(|pt| block.contains(pt)) {
                        hovered_note = Some(n);
                    }
                    if let Some(point) = hit_pos.filter(|point| block.contains(*point)) {
                        hit = Some((i, end - point.x < 6.));
                    }
                }
                if let Some(b) = playhead.filter(|b| *b >= left && *b < left + f64::from(span)) {
                    let head = pos2(x(b), rect.top());
                    p.vline(head.x, rect.y_range(), (5., Color32::from_black_alpha(120)));
                    p.vline(head.x, rect.y_range(), (2., GOLD));
                    p.add(egui::Shape::convex_polygon(
                        vec![
                            head + vec2(-6., 0.),
                            head + vec2(6., 0.),
                            head + vec2(0., 9.),
                        ],
                        GOLD,
                        egui::Stroke::NONE,
                    ));
                }
                if response.hovered() {
                    let hover = ui.input(|i| i.pointer.hover_pos());
                    if let Some(pt) = hover.filter(|pt| pt.x > x0 && pt.y >= y0) {
                        let r = ((pt.y - y0) / row) as usize;
                        if let Some(&pitch) = keys.get(r) {
                            let beat = left + (f64::from((pt.x - x0) / bw) / g).floor() * g;
                            let cursor = Rect::from_min_max(
                                pos2(x(beat), y(r)),
                                pos2(x(beat + g), y(r + 1)),
                            );
                            p.rect_stroke(cursor, 2., (1., GOLD), egui::StrokeKind::Inside);
                            response.clone().on_hover_ui_at_pointer(|ui| {
                                if let Some(n) = hovered_note {
                                    ui.label(format!(
                                        "{}   Beat {:.3}   Velocity {}",
                                        pitch_name(pitch),
                                        n.start,
                                        n.velocity.value()
                                    ));
                                } else {
                                    ui.label(format!("{}   Beat {beat:.3}", pitch_name(pitch)));
                                }
                            });
                        }
                    }
                }
                if response.drag_started() {
                    if let Some((i, resize)) = hit {
                        if !self.group.indices.contains(&i) {
                            self.select(i, false);
                        }
                        self.drag =
                            Some((self.group.indices.iter().map(|&i| ns[i]).collect(), resize));
                    } else if let Some(point) = hit_pos.filter(|p| p.x >= x0 && p.y >= y0) {
                        self.clear_selection();
                        self.group.rectangle = Some(point);
                    }
                }
                if let Some(a) = area {
                    p.rect_filled(a, 1., Color32::from_rgba_unmultiplied(96, 210, 182, 40));
                    p.rect_stroke(a, 1., (1., ACCENT), egui::StrokeKind::Inside);
                    self.group.indices = boxed;
                    self.selected = self.group.indices.last().copied();
                }
                if response.dragged()
                    && let Some((original, resize)) = &self.drag
                {
                    let delta = ui
                        .input(|s| {
                            s.pointer
                                .interact_pos()
                                .zip(s.pointer.press_origin())
                                .map(|(a, b)| a - b)
                        })
                        .unwrap_or_default();
                    let shift = snap(f64::from(delta.x / bw), g);
                    let dy = (delta.y / row).round() as i32;
                    if map.is_empty() {
                        let pitches: Vec<_> = (0..=MIDI_MAX_PITCH).rev().collect();
                        self.drag_notes(ns, original, *resize, (shift, dy), &pitches, last);
                    } else {
                        self.drag_notes(ns, original, *resize, (shift, dy), &keys, last);
                    }
                    changed = true;
                }
                if response.drag_stopped() {
                    self.drag = None;
                    self.group.rectangle = None;
                }
                p.vline(x(self.group.insert), rect.top()..=y0, (2., GOLD));
                if response.clicked() || response.secondary_clicked() {
                    if let Some((i, _)) = hit {
                        remove = response.secondary_clicked();
                        if !remove || !self.group.indices.contains(&i) {
                            self.select(
                                i,
                                !remove && ui.input(|s| s.modifiers.shift || s.modifiers.command),
                            );
                        }
                        if !remove {
                            audition = Some((ns[i].pitch, ns[i].velocity));
                        }
                    } else if let Some(pt) = pos.filter(|p| p.y < y0 && p.x >= x0) {
                        self.group.insert = snap(left + f64::from((pt.x - x0) / bw), g).min(last);
                    } else if let Some(pos) = pos.filter(|p| p.y >= y0)
                        && let Some(&pitch) = keys.get(((pos.y - y0) / row) as usize)
                    {
                        audition = Some((pitch, Velocity::default()));
                        if pos.x >= x0 && response.clicked() {
                            let start = left + (f64::from((pos.x - x0) / bw) / g).floor() * g;
                            if start < last {
                                self.select(ns.len(), false);
                                ns.push(Note {
                                    id: pitch,
                                    pitch,
                                    velocity: Velocity::default(),
                                    start,
                                    end: (start + g).min(last),
                                });
                                changed = true;
                            }
                        }
                    }
                }
            });
        changed |= self.velocity_lane(ui, ns, left, span, gutter);
        (changed, audition, remove)
    }

    fn velocity_lane(
        &mut self,
        ui: &mut egui::Ui,
        notes: &mut [Note],
        left: f64,
        span: u32,
        gutter: f32,
    ) -> bool {
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width().max(380.), 70.),
            egui::Sense::hover(),
        );
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4., Color32::from_gray(25));
        p.text(
            rect.left_center() + vec2(5., -10.),
            egui::Align2::LEFT_CENTER,
            "Velocity",
            egui::FontId::monospace(12.),
            Color32::LIGHT_GRAY,
        );
        let legend = rect.left_center() + vec2(5., 2.);
        for i in 0..=6 {
            let velocity = Velocity::new(1 + i * ((Velocity::MAX - 1) / 6)).unwrap();
            let swatch = Rect::from_min_size(legend + vec2(f32::from(i) * 9., 0.), vec2(9., 5.));
            p.rect_filled(swatch, 0., velocity_color(velocity));
        }
        p.text(
            legend + vec2(0., 9.),
            egui::Align2::LEFT_TOP,
            "1       127",
            egui::FontId::monospace(10.),
            Color32::LIGHT_GRAY,
        );
        let bw = (rect.width() - gutter) / span as f32;
        let x = |beat: f64| rect.left() + gutter + (beat - left) as f32 * bw;
        for beat in 0..span {
            p.vline(
                x(left + f64::from(beat)),
                rect.y_range(),
                (1., Color32::from_gray(55)),
            );
        }
        let mut changed = false;
        // Put simultaneous notes side by side so a chord has one handle per note.
        let mut i = 0;
        while i < notes.len() {
            let beat = notes[i].start;
            let end = i + notes[i..].iter().take_while(|n| n.start == beat).count();
            if beat >= left && beat < left + f64::from(span) {
                let next = notes
                    .get(end)
                    .filter(|n| n.start > beat)
                    .map_or(rect.right(), |n| x(n.start).min(rect.right()));
                let width = ((next - x(beat)) / (end - i) as f32).min(13.);
                for (j, n) in notes[i..end].iter_mut().enumerate() {
                    let index = i + j;
                    let area = Rect::from_min_size(
                        pos2(x(beat) + width * j as f32, rect.top()),
                        vec2(width, rect.height()),
                    );
                    let response = ui
                        .interact(
                            area,
                            ui.id().with(("velocity", index)),
                            egui::Sense::click_and_drag(),
                        )
                        .on_hover_cursor(egui::CursorIcon::ResizeVertical);
                    if (response.clicked() || response.dragged())
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        self.select(index, false);
                        let fraction = ((area.bottom() - pos.y) / area.height()).clamp(0., 1.);
                        let value = (fraction * f32::from(Velocity::MAX)).round() as u8;
                        n.velocity = Velocity::new(value.max(1)).unwrap();
                        changed = true;
                    }
                    let mut bar = area.shrink2(vec2(1.0_f32.min(width * 0.15), 0.));
                    bar.set_top(area.bottom() - (area.height() * n.velocity.gain() as f32).max(2.));
                    paint_velocity(&p, bar, n.velocity, self.group.indices.contains(&index));
                    response.on_hover_text(format!(
                        "{} · Velocity {}",
                        pitch_name(n.pitch),
                        n.velocity.value()
                    ));
                }
            }
            i = end;
        }
        changed
    }

    pub fn tempo(&mut self, ui: &mut egui::Ui, song: &mut Song) {
        ui.horizontal_wrapped(|ui| {
            ui.label("BPM");
            ui.add(
                egui::DragValue::new(&mut song.settings.bpm)
                    .range(config::MIN_BPM..=config::MAX_BPM)
                    .speed(0.1),
            );
            ui.label("Beats");
            let end = song
                .tracks
                .iter()
                .filter_map(|t| t.events.last())
                .map(|e| e.position_beats)
                .chain(song.tempo_changes.iter().map(|t| t.position_beats))
                .fold(0.0, f64::max);
            ui.add(
                egui::DragValue::new(&mut song.settings.beats)
                    .range((end as u32 + 1)..=config::MAX_LOOP_BEATS),
            );
            let meter = &mut song.time_signature;
            ui.label("Time signature");
            ui.add(egui::DragValue::new(&mut meter.numerator).range(1..=TimeSignature::MAX_NUMERATOR));
            ui.label("/");
            egui::ComboBox::from_id_salt("denominator").width(48.)
                .selected_text(meter.denominator.to_string()).show_ui(ui, |ui| {
                    for d in TimeSignature::DENOMINATORS {
                        ui.selectable_value(&mut meter.denominator, d, d.to_string());
                    }
                });
            meter.pickup = meter.pickup.min(meter.numerator - 1);
            ui.label("Pickup");
            ui.add(egui::DragValue::new(&mut meter.pickup).range(0..=meter.numerator-1))
                .on_hover_text("Notes before bar 1, measured in units of the bottom number. Zero starts on the downbeat.");
            ui.weak("Beat 0 starts the song · BPM counts quarters");
        });
        egui::CollapsingHeader::new(format!("Tempo changes ({})", song.tempo_changes.len()))
            .id_salt("tempo_changes")
            .show(ui, |ui| {
                let mut remove = None;
                for (i, t) in song.tempo_changes.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label("Beat");
                        ui.add(
                            egui::DragValue::new(&mut t.position_beats)
                                .speed(0.1)
                                .range(0.001..=song.settings.beats as f64 - 0.001),
                        );
                        ui.label("BPM");
                        ui.add(
                            egui::DragValue::new(&mut t.bpm)
                                .speed(0.1)
                                .range(config::MIN_BPM..=config::MAX_BPM),
                        );
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    song.tempo_changes.remove(i);
                }
                ui.horizontal(|ui| {
                    ui.label("New change at");
                    ui.add(
                        egui::DragValue::new(&mut self.tempo_beat)
                            .speed(0.25)
                            .range(0.001..=song.settings.beats as f64 - 0.001),
                    );
                    if ui
                        .add_enabled(
                            song.tempo_changes.len() < config::MAX_TEMPO_CHANGES
                                && !song
                                    .tempo_changes
                                    .iter()
                                    .any(|c| c.position_beats == self.tempo_beat),
                            egui::Button::new("Add tempo"),
                        )
                        .clicked()
                    {
                        song.tempo_changes.push(TempoChange {
                            position_beats: self.tempo_beat,
                            bpm: song.settings.bpm,
                        });
                    }
                });
                song.tempo_changes
                    .sort_by(|a, b| a.position_beats.total_cmp(&b.position_beats));
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song() -> Song {
        engine::storage::songs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/hey_jude.json"
        ))
        .unwrap()
    }

    #[test]
    fn follow_pages_at_the_zoom_width_and_wraps_at_loop_start() {
        let mut roll = Roll {
            span: 8,
            ..Default::default()
        };
        for (beat, origin) in [(7.99, 0), (8., 8), (18.5, 16), (0., 0)] {
            roll.follow_playhead(Some(beat), 19);
            assert_eq!(roll.origin, origin);
        }
        roll.span = 4;
        roll.follow_playhead(Some(13.5), 19);
        assert_eq!(roll.origin, 12);
        roll.follow_playhead(None, 19);
        assert_eq!(roll.origin, 12);
        roll.manual_scroll = true;
        roll.follow_playhead(Some(0.), 19);
        assert_eq!(roll.origin, 12);
    }

    #[test]
    fn velocity_lane_edits_only_the_clicked_chord_member() {
        let mut song = song();
        let t = &mut song.tracks[0];
        let mut ns = notes(t);
        ns.truncate(1);
        ns.push(Note {
            pitch: ns[0].pitch + 4,
            ..ns[0]
        });
        let left = ns[0].start;
        let ctx = egui::Context::default();
        let mut roll = Roll::default();
        let mut target = egui::Pos2::ZERO;
        for down in [None, Some(true), Some(false)] {
            let mut input = egui::RawInput::default();
            if let Some(pressed) = down {
                input.events = vec![
                    egui::Event::PointerMoved(target),
                    egui::Event::PointerButton {
                        pos: target,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ];
            }
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    target = ui.cursor().min + vec2(78. + 19., 35.);
                    roll.velocity_lane(ui, &mut ns, left, 8, 78.);
                });
            });
        }
        commit(t, &mut ns, 32).unwrap();
        let result = notes(t);
        assert_eq!(result[0].velocity.value(), 127);
        assert_eq!(result[1].velocity.value(), 64);
        assert_eq!(roll.selected, Some(1));
    }

    #[test]
    fn moving_notes_across_each_other_keeps_release_pairs_valid() {
        let mut song = song();
        let t = &mut song.tracks[0];
        let mut ns = notes(t);
        let mut copy = ns[0];
        move_to(&mut copy, 0.25, 31.999);
        ns.push(copy);
        commit(t, &mut ns, 32).unwrap();
        let result = notes(t);
        assert_ne!(result[0].id, result[1].id);
        assert_eq!(result[1].start, 0.25);
        assert_eq!(result[1].end, copy.end);
        song.validate().unwrap();
    }

    #[test]
    fn failed_edit_keeps_track_and_moving_to_loop_end_is_valid() {
        let mut song = song();
        let t = &mut song.tracks[0];
        let original = t.events.clone();
        let mut ns = notes(t);
        ns[0].end = 32.;
        assert!(commit(t, &mut ns, 32).is_err());
        assert_eq!(t.events, original);
        move_to(&mut ns[0], 32., 31.999);
        commit(t, &mut ns, 32).unwrap();
        song.validate().unwrap();
    }
}
