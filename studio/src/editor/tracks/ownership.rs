//! Keep the existing mixer IDs on disk, but never share an editable instrument between tracks.
use super::*;

impl Draft {
    /// Older files and live mixer snapshots may route several loops to one synth.
    pub(in crate::editor) fn separate_tracks(&mut self) -> Result<(), String> {
        let mut seen = [false; config::NOTE_ID_COUNT];
        for index in 0..self.song.tracks.len() {
            let source = self.song.tracks[index].instrument_id;
            if std::mem::replace(&mut seen[usize::from(source)], true) {
                let id = self.copy_instrument(source, false)?;
                self.song.tracks[index].instrument_id = id;
            }
        }
        Ok(())
    }

    fn copy_instrument(&mut self, source: u8, rename: bool) -> Result<u8, String> {
        let mut slot = self
            .song
            .instrument(source)
            .ok_or("Missing track instrument")?
            .clone();
        let id = unused(self.song.instruments.iter().map(|i| i.id)).map_err(
            |_| "Each track needs its own instrument. All 255 instrument IDs are in use.",
        )?;
        slot.id = id;
        if rename {
            let suffix = " copy";
            let mut name = slot.label().to_owned();
            while name.len() + suffix.len() > config::MAX_SYNTH_NAME_BYTES {
                name.pop();
            }
            slot.name = name + suffix;
        }
        if let Some(settings) = self.settings(source) {
            self.patches.push((id, settings));
        }
        self.song.instruments.push(slot);
        Ok(id)
    }

    pub(super) fn duplicate_track(&mut self, index: usize) -> Result<(), String> {
        let id = unused(self.song.tracks.iter().map(|t| t.id))?;
        let mut copy = self.song.tracks[index].clone();
        copy.id = id;
        copy.instrument_id = self.copy_instrument(copy.instrument_id, true)?;
        copy.solo = false;
        self.song.tracks.insert(index + 1, copy);
        Ok(())
    }

    pub(super) fn remove_track(&mut self, index: usize) {
        let song = &mut self.song;
        let removed = song.tracks.remove(index).instrument_id;
        // A mixer needs at least one playable instrument even with no recorded parts.
        if song.instruments.len() == 1 {
            return;
        }
        song.instruments.retain(|i| i.id != removed);
        self.patches.retain(|(id, _)| *id != removed);
        if song.selected_instrument == removed {
            song.selected_instrument = song.instruments[0].id;
        }
        if let Some(routes) = &mut song.note_routes {
            routes.retain(|r| r.synth_id != removed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(song: Song) -> Draft {
        let mut draft = Draft {
            song,
            patches: vec![],
            kit: DrumKit::default(),
        };
        draft.sync_patches();
        draft
    }

    #[test]
    fn shared_tracks_split_and_save_as_independent_parts() {
        let mut song = storage::songs::get("fur_elise").unwrap();
        song.tracks[1].instrument_id = song.tracks[0].instrument_id;
        let routes = song.resolved_note_routes();
        let mut draft = draft(song);
        draft.separate_tracks().unwrap();
        let first = draft.song.tracks[0].instrument_id;
        let second = draft.song.tracks[1].instrument_id;
        assert_ne!(first, second);
        assert_eq!(draft.settings(first), draft.settings(second));
        let copy = draft
            .song
            .instruments
            .iter_mut()
            .find(|i| i.id == second)
            .unwrap();
        copy.name = "Answer".into();
        copy.kind = InstrumentKind::Guitar;
        draft.separate_tracks().unwrap();

        let path =
            std::env::temp_dir().join(format!("independent-tracks-{}.json", std::process::id()));
        let path = path.to_str().unwrap();
        storage::songs::write(path, &draft.song).unwrap();
        let saved = storage::songs::read(path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(saved.resolved_note_routes(), routes);
        assert_eq!(saved.instrument(first).unwrap().name, "Melody I");
        assert_eq!(saved.instrument(first).unwrap().kind, InstrumentKind::Piano);
        assert_eq!(saved.instrument(second).unwrap().name, "Answer");
        assert_eq!(
            saved.instrument(second).unwrap().kind,
            InstrumentKind::Guitar
        );
        assert!(saved == draft.song);
    }

    #[test]
    fn duplicate_drum_mapping_is_independent_and_delete_reclaims_its_id() {
        let mut draft = draft(storage::songs::get("hey_jude").unwrap());
        let before = draft.clone();
        let index = draft
            .song
            .tracks
            .iter()
            .position(|t| {
                !draft
                    .song
                    .instrument(t.instrument_id)
                    .unwrap()
                    .drum_map
                    .is_empty()
            })
            .unwrap();
        let source = draft.song.tracks[index].instrument_id;
        draft.duplicate_track(index).unwrap();
        let copy = draft.song.tracks[index + 1].instrument_id;
        let range = draft.song.instrument(source).unwrap().drum_map[0];
        let instrument = draft
            .song
            .instruments
            .iter_mut()
            .find(|i| i.id == copy)
            .unwrap();
        assert_eq!(instrument.drum_map[0], range);
        instrument.drum_map[0].gain = 0.25;
        assert_eq!(draft.song.instrument(source).unwrap().drum_map[0], range);
        draft.remove_track(index + 1);
        assert!(draft == before);
        draft.remove_track(0);
        draft.song.validate().unwrap();
    }

    #[test]
    fn a_copy_inherits_mixer_edits_without_overriding_the_character_role() {
        let song = blank(44100);
        let mut synth = NamedSynth::from(song.instruments[0].clone());
        synth.settings.amplitude = 0.25;
        let mut editor = Editor::default();
        editor.open(song, &[synth], None).unwrap();
        editor.draft.as_mut().unwrap().duplicate_track(0).unwrap();
        assert!(editor.mixer_overrides().is_empty());
        let draft = editor.draft.as_mut().unwrap();
        draft.patches[0].1.amplitude = 0.15;
        draft.duplicate_track(0).unwrap();
        let overrides = editor.mixer_overrides();
        assert_eq!(overrides.len(), 2);
        assert!(
            overrides
                .iter()
                .all(|(_, settings)| settings.amplitude == 0.15)
        );
    }

    #[test]
    fn no_available_instrument_id_leaves_the_original_unchanged() {
        let mut song = blank(44100);
        for id in 2..=u8::MAX {
            song.instruments.push(Instrument {
                id,
                ..song.instruments[0].clone()
            });
        }
        let mut draft = draft(song);
        let before = draft.clone();
        assert!(draft.duplicate_track(0).is_err());
        assert!(draft == before);
    }
}
