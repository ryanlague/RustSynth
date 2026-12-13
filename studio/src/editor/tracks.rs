use super::*;
use crate::instrument::Instrument;

#[derive(Default)]
pub(super) struct Tracks {
    kind: Option<InstrumentKind>,
    confirm_delete: Option<u8>,
}

fn unused(ids: impl Iterator<Item = u8>) -> Result<u8, String> {
    let mut used = [false; config::NOTE_ID_COUNT];
    for id in ids {
        used[usize::from(id)] = true;
    }
    (1..=u8::MAX)
        .find(|id| !used[usize::from(*id)])
        .ok_or_else(|| "No free IDs".into())
}

fn add(song: &mut Song, kind: InstrumentKind, kit: DrumKit) -> Result<(), String> {
    if TrackRole::for_instrument(kind) == TrackRole::Percussion {
        drums::Drums::add_track(song, kit.definition().mappings)?;
        return Ok(());
    }
    let id = unused(song.tracks.iter().map(|t| t.id))?;
    let instrument_id = unused(song.instruments.iter().map(|i| i.id))?;
    song.instruments.push(Instrument {
        id: instrument_id,
        name: kind.preset().name.into(),
        kind,
        drum_map: Vec::new(),
    });
    song.tracks.push(SongTrack {
        id,
        instrument_id,
        role: None,
        requires_polyphony: false,
        assignment_priority: 0,
        input: song.resolved_inputs().first().map(|i| i.id),
        muted: false,
        solo: false,
        volume: 0.8,
        events: vec![],
    });
    Ok(())
}

pub(super) fn blank(rate: u32) -> Song {
    let mut song = Song {
        version: config::PROJECT_FORMAT_VERSION,
        inputs: None,
        note_routes: None,
        sample_rate: rate,
        settings: Default::default(),
        tempo_changes: vec![],
        click_enabled: false,
        click_solo: false,
        selected_instrument: 1,
        instruments: vec![],
        tracks: vec![],
    };
    add(&mut song, InstrumentKind::Piano, DrumKit::default()).expect("empty song has room");
    song
}
impl Tracks {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &mut Song,
        index: &mut usize,
        kit: DrumKit,
    ) -> Result<bool, String> {
        let kind = self.kind.get_or_insert(InstrumentKind::Piano);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| -> Result<(), String> {
            egui::ComboBox::from_id_salt("new-instrument")
                .selected_text(if *kind == InstrumentKind::Kick {
                    "Drum kit"
                } else {
                    kind.preset().name
                })
                .show_ui(ui, |ui| {
                    for k in InstrumentKind::ALL {
                        if TrackRole::for_instrument(k) != TrackRole::Percussion {
                            ui.selectable_value(kind, k, k.preset().name);
                        }
                    }
                    ui.selectable_value(kind, InstrumentKind::Kick, "Drum kit");
                });
            if ui.button("+ Track").clicked() {
                add(song, *kind, kit)?;
                *index = song.tracks.len() - 1;
                changed = true;
            }
            let Some(track) = song.tracks.get(*index) else {
                return Ok(());
            };
            let id = track.id;
            let instrument_id = track.instrument_id;
            if ui.button("Duplicate track").clicked() {
                let mut copy = track.clone();
                copy.id = unused(song.tracks.iter().map(|t| t.id))?;
                copy.solo = false;
                *index += 1;
                song.tracks.insert(*index, copy);
                changed = true;
            }
            if ui.button("Delete track").clicked() {
                self.confirm_delete = Some(id);
            }
            if self.confirm_delete == Some(id) {
                if ui.button(format!("Remove track {id}?")).clicked() {
                    song.tracks.remove(*index);
                    *index = index.saturating_sub(1);
                    changed = true;
                    self.confirm_delete = None;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_delete = None;
                }
            }
            if !changed
                && let Some(slot) = song.instruments.iter_mut().find(|s| s.id == instrument_id)
            {
                ui.label("Instrument");
                ui.add(egui::TextEdit::singleline(&mut slot.name).desired_width(105.))
                    .on_hover_text("Shared by tracks using this instrument");
            }
            Ok(())
        })
        .inner?;
        if let Some(track) = song.tracks.get_mut(*index) {
            ui.horizontal_wrapped(|ui| {
                ui.label("Assign");
                for i in &song.instruments {
                    if ui
                        .selectable_label(track.instrument_id == i.id, i.label())
                        .clicked()
                        && track.instrument_id != i.id
                    {
                        let mapped = track.events.iter().all(|e| match e.event {
                            crate::looper::LoopNoteEvent::On { pitch, .. } => {
                                i.drum_map.is_empty()
                                    || i.drum_map
                                        .iter()
                                        .any(|r| (r.first..=r.last).contains(&pitch))
                            }
                            _ => true,
                        });
                        if mapped {
                            track.instrument_id = i.id;
                            track.role = None;
                            changed = true;
                        } else {
                            self.confirm_delete = None;
                            ui.colored_label(GOLD, "Unmapped pitches");
                        }
                    }
                }
                changed |= ui.checkbox(&mut track.muted, "Mute").changed();
                changed |= ui.checkbox(&mut track.solo, "Solo").changed();
            });
        }
        Ok(changed)
    }
}
