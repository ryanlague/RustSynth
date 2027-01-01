mod ownership;
mod priority;
mod recording;
use super::*;
use crate::instrument::Instrument;

#[derive(Default)]
pub(super) struct Tracks {
    confirm_delete: Option<u8>,
    priority_open: bool,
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

fn add(song: &mut Song, typ: TrackType, kit: DrumKit) -> Result<(), String> {
    let TrackType::Single(kind) = typ else {
        drums::Drums::add_track(song, kit.definition().mappings)?;
        return Ok(());
    };
    let id = unused(song.tracks.iter().map(|t| t.id))?;
    let instrument_id = unused(song.instruments.iter().map(|i| i.id))?;
    song.instruments.push(Instrument {
        id: instrument_id,
        name: typ.label(),
        kind,
        drum_map: Vec::new(),
    });
    song.tracks.push(SongTrack {
        audio: None,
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
        time_signature: Default::default(),
        tempo_changes: vec![],
        click_enabled: false,
        click_solo: false,
        selected_instrument: 1,
        instruments: vec![],
        tracks: vec![],
    };
    add(
        &mut song,
        TrackType::Single(InstrumentKind::Piano),
        DrumKit::default(),
    )
    .expect("empty song has room");
    song
}
impl Tracks {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        draft: &mut Draft,
        index: &mut usize,
        set: &InstrumentSet,
        sounds: &storage::sounds::Patches,
    ) -> Result<bool, String> {
        ui.add_space(4.);
        crate::theme::panel(ui)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 5.;
                let wide = ui.available_width() >= 950.;
                ui.columns(if wide { 2 } else { 1 }, |columns| {
                    let ui = &mut columns[0];
                    let mut restart = self.track_bar(ui, draft, index, set.drums)?;
                    if draft.song.tracks.is_empty() {
                        return Ok(restart);
                    }
                    if let Some(stem) = &mut draft.song.tracks[*index].audio {
                        restart |= recording::timing(ui, stem)?;
                        let ui = &mut columns[usize::from(wide)];
                        restart |= volume(ui, &mut draft.song.tracks[*index]);
                        priority::show(ui, &mut self.priority_open, &mut draft.song, *index);
                        return Ok(restart);
                    }
                    let (track, slot, switched) = track_settings(ui, draft, *index, set.drums)?;
                    restart |= switched;
                    restart |= playback(ui, track, slot, set, sounds);

                    let ui = &mut columns[usize::from(wide)];
                    restart |= volume(ui, track);
                    priority::show(ui, &mut self.priority_open, &mut draft.song, *index);
                    Ok(restart)
                })
            })
            .inner
    }

    fn track_bar(
        &mut self,
        ui: &mut egui::Ui,
        draft: &mut Draft,
        index: &mut usize,
        kit: DrumKit,
    ) -> Result<bool, String> {
        let selected = draft.song.tracks.get(*index).map(|track| track.id);
        if selected != self.confirm_delete {
            self.confirm_delete = None;
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| -> Result<(), String> {
            let song = &mut draft.song;
            ui.colored_label(ACCENT, egui::RichText::new("Track").strong());
            if let Some(track) = song.tracks.get(*index) {
                select_track(ui, song, index, track);
            }
            if let Some(file) = recording::menu(ui) {
                recording::add_vocal(song, kit, file)?;
                *index = song.tracks.len() - 1;
                changed = true;
                return Ok(());
            }
            if let Some(kind) = new_track_menu(ui) {
                add(song, kind, kit)?;
                *index = song.tracks.len() - 1;
                changed = true;
                return Ok(());
            }
            let Some(track) = song.tracks.get(*index) else {
                return Ok(());
            };
            let id = track.id;
            let mut duplicate = false;
            ui.menu_button("…", |ui| {
                if ui.button("Duplicate track").clicked() {
                    duplicate = true;
                    ui.close();
                }
                if ui.button("Delete track…").clicked() {
                    self.confirm_delete = Some(id);
                    ui.close();
                }
            })
            .response
            .on_hover_text("Track actions");
            if duplicate {
                draft.duplicate_track(*index)?;
                *index += 1;
                changed = true;
                return Ok(());
            }
            if self.confirm_delete == Some(id) {
                if ui.button(format!("Remove track {id}?")).clicked() {
                    draft.remove_track(*index);
                    *index = index.saturating_sub(1);
                    changed = true;
                    self.confirm_delete = None;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_delete = None;
                }
            }
            Ok(())
        })
        .inner?;
        Ok(changed)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TrackType {
    Single(InstrumentKind),
    Kit,
}

impl TrackType {
    fn choices() -> impl Iterator<Item = Self> {
        InstrumentKind::ALL
            .into_iter()
            .filter(|kind| TrackRole::for_instrument(*kind) != TrackRole::Percussion)
            .map(Self::Single)
            .chain([Self::Kit])
    }

    fn label(self) -> String {
        match self {
            Self::Kit => "Drum kit",
            Self::Single(InstrumentKind::Piano) => "Piano",
            Self::Single(InstrumentKind::Keys) => "Keys",
            Self::Single(InstrumentKind::Pad) => "Pad",
            Self::Single(InstrumentKind::Lead) => "Synth lead",
            Self::Single(kind) => return kind.preset().name,
        }
        .into()
    }

    fn apply(self, slot: &mut Instrument, track: &mut SongTrack, kit: DrumKit) {
        match self {
            Self::Kit => {
                slot.kind = InstrumentKind::Kick;
                slot.drum_map = kit.definition().mappings;
                track.role = None;
                track.requires_polyphony = false;
            }
            Self::Single(kind) => {
                if TrackRole::for_instrument(slot.kind) == TrackRole::Percussion {
                    track.role = None;
                }
                slot.kind = kind;
                slot.drum_map.clear();
            }
        }
    }
}

fn track_settings<'a>(
    ui: &mut egui::Ui,
    draft: &'a mut Draft,
    index: usize,
    kit: DrumKit,
) -> Result<(&'a mut SongTrack, &'a Instrument, bool), String> {
    let track = &mut draft.song.tracks[index];
    let slot = draft
        .song
        .instruments
        .iter_mut()
        .find(|i| i.id == track.instrument_id)
        .ok_or("Missing track instrument")?;
    let current = if slot.drum_map.is_empty() {
        TrackType::Single(slot.kind)
    } else {
        TrackType::Kit
    };
    let mut choice = current;
    ui.horizontal_wrapped(|ui| {
        ui.label("Track name");
        ui.add(
            egui::TextEdit::singleline(&mut slot.name)
                .desired_width(145.)
                .hint_text(current.label()),
        );
        ui.label("Type").on_hover_text(
            "Chooses the instrument family for band assignment and the default sound role.",
        );
        egui::ComboBox::from_id_salt("track_type")
            .width(140.)
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for option in TrackType::choices() {
                    let allowed =
                        option != TrackType::Kit || current == option || can_play_kit(track, kit);
                    ui.add_enabled_ui(allowed, |ui| {
                        ui.selectable_value(&mut choice, option, option.label())
                    })
                    .response
                    .on_disabled_hover_text(
                        "Some notes are outside the character’s drum kit mapping.",
                    );
                }
            });
    });
    if choice != current {
        choice.apply(slot, track, kit);
        draft.patches.retain(|(id, _)| *id != slot.id);
    }
    Ok((track, slot, choice != current))
}

fn can_play_kit(track: &SongTrack, kit: DrumKit) -> bool {
    let map = kit.definition().mappings;
    track.events.iter().all(|e| match e.event {
        crate::looper::LoopNoteEvent::On { pitch, .. } => {
            map.iter().any(|r| (r.first..=r.last).contains(&pitch))
        }
        _ => true,
    })
}

fn playback(
    ui: &mut egui::Ui,
    track: &mut SongTrack,
    slot: &Instrument,
    set: &InstrumentSet,
    sounds: &storage::sounds::Patches,
) -> bool {
    let previous = track.resolved_role(slot.kind);
    ui.horizontal_wrapped(|ui| {
        ui.label("Sound role").on_hover_text(
            "Choose the character’s sound for this track. Chords also works for single notes.",
        );
        if previous == TrackRole::Percussion {
            ui.strong("Drums");
            ui.colored_label(ACCENT, set.drums.name());
            ui.weak("Each note selects a drum.");
            return;
        }
        let default = TrackRole::for_instrument(slot.kind);
        let auto = PITCHED_ROLES
            .iter()
            .find(|(role, _)| *role == default)
            .unwrap()
            .1;
        ui.selectable_value(&mut track.role, None, format!("Auto · {auto}"))
            .on_hover_text("Follow the track type when it changes");
        for (role, name) in PITCHED_ROLES {
            ui.selectable_value(&mut track.role, Some(role), name)
                .on_hover_text("Keep this role even when the track type changes");
        }
        let voice = set
            .pitched_voice(track.resolved_role(slot.kind))
            .expect("pitched role");
        ui.separator();
        ui.colored_label(ACCENT, sound_picker::role_name(&voice, sounds));
        let mode = if track.requires_polyphony {
            "Polyphonic"
        } else {
            voice.settings().mode.name()
        };
        ui.label(format!("· {mode}"))
            .on_hover_text("Current playback mode for this track");
    });
    if previous != TrackRole::Percussion {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut track.requires_polyphony, "Keep overlapping notes")
                .on_hover_text("Force polyphonic playback for this track without changing the character’s sound.");
            ui.weak(if track.requires_polyphony {
                "Notes can ring together on any character."
            } else {
                "The character decides how notes overlap."
            });
        });
    }
    previous != track.resolved_role(slot.kind)
}

fn volume(ui: &mut egui::Ui, track: &mut SongTrack) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(ACCENT, egui::RichText::new("Volume").strong());
        ui.add(egui::Slider::new(&mut track.volume, 0.0..=1.0).fixed_decimals(2));
        changed |= ui
            .toggle_value(&mut track.muted, "Mute")
            .on_hover_text("Silence this track in the song")
            .changed();
        changed |= ui
            .toggle_value(&mut track.solo, "Solo")
            .on_hover_text("Hear only soloed tracks in the song")
            .changed();
    });

    changed
}

fn select_track(ui: &mut egui::Ui, song: &Song, index: &mut usize, track: &SongTrack) {
    let label = |track: &SongTrack| {
        let name = song
            .instrument(track.instrument_id)
            .map_or_else(|| "?".into(), |i| i.label());
        format!("{} · {name}", track.id)
    };
    egui::ComboBox::from_id_salt("selected_track")
        .width(165.)
        .truncate()
        .selected_text(label(track))
        .show_ui(ui, |ui| {
            for (i, t) in song.tracks.iter().enumerate() {
                ui.selectable_value(index, i, label(t));
            }
        });
}

fn new_track_menu(ui: &mut egui::Ui) -> Option<TrackType> {
    let mut add_kind = None;
    ui.menu_button("+ Add track", |ui| {
        ui.weak("Choose a track type");
        for kind in TrackType::choices() {
            if ui.button(kind.label()).clicked() {
                add_kind = Some(kind);
                ui.close();
            }
        }
    });
    add_kind
}
