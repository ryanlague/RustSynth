//! Named items belong to the active editor. Songs and mixer profiles use files instead.
use super::*;

impl Editor {
    pub fn library_items(&mut self, tab: Tab) -> Result<(Vec<String>, String), String> {
        let draft = self.draft.as_ref().ok_or("No active editor")?;
        let (names, selected) = match tab {
            Tab::Sound => {
                self.designer.library = storage::sounds::patches(storage::sounds::DIRECTORY)?;
                let sound = self.selected_sound(draft).ok();
                let name = self
                    .designer
                    .library
                    .iter()
                    .find(|(_, s)| Some(**s) == sound)
                    .map(|(n, _)| n.clone());
                (self.designer.library.keys().cloned().collect(), name)
            }
            Tab::Drums if !self.workspace.song_mapping => (
                storage::drum_kits::saved_names()?,
                self.workspace.kit.as_ref().map(|k| {
                    if self.workspace.edited_kit().is_some() {
                        format!("{} kit", self.character_name())
                    } else {
                        k.name.clone()
                    }
                }),
            ),
            Tab::Drums => (
                storage::drum_kits::saved_names()?,
                self.drums.current(&draft.song).map(|i| i.name.clone()),
            ),
            Tab::Character => (
                self.band.character_names()?,
                Some(self.character.profile.name.clone()),
            ),
            Tab::Band => (storage::bands::names()?, Some(self.band.name.clone())),
            Tab::Song => return Err("Songs use project files".into()),
        };
        Ok((names, selected.unwrap_or_default()))
    }

    pub fn save_item(&mut self, tab: Tab, name: &str) -> Result<(), String> {
        let draft = self.draft.as_ref().ok_or("No active editor")?;
        match tab {
            Tab::Sound => {
                let patch = self.selected_sound(draft)?;
                self.designer.library =
                    storage::sounds::save(storage::sounds::DIRECTORY, name, patch)?;
                let target = if self.workspace.session_sound {
                    changes::Target::Mixer(self.designer.target)
                } else {
                    changes::Target::Role(self.character.profile.id, self.workspace.role)
                };
                self.designer.references.select(target, name);
            }
            Tab::Drums if !self.workspace.song_mapping => {
                let mut file = self.workspace.kit.clone().ok_or("No drum kit")?;
                file.name = name.into();
                storage::drum_kits::save(storage::drum_kits::DIRECTORY, &file)?;
                let kit = DrumKit::register(file)?;
                self.character.profile.instruments.drums = kit;
                self.workspace.set_kit(kit);
                self.recovery.schedule();
            }
            Tab::Drums => self
                .drums
                .save(draft, storage::drum_kits::DIRECTORY, name)?,
            Tab::Character => {
                if self.workspace.edited_kit().is_some() {
                    return Err(
                        "Save or reset the edited drum kit before saving this character.".into(),
                    );
                }
                self.character.save(storage::characters::DIRECTORY, name)?;
                self.workspace.saved = Some(self.character.profile.clone());
                self.band.refresh()?;
            }
            Tab::Band => self.band.save(storage::bands::DIRECTORY, name)?,
            Tab::Song => return Err("Songs use project files".into()),
        }
        self.error.clear();
        Ok(())
    }

    pub fn load_item(
        &mut self,
        tab: Tab,
        name: &str,
        output: Option<&AudioOutput>,
    ) -> Result<(), String> {
        let draft = self.draft.as_mut().ok_or("No active editor")?;

        match tab {
            Tab::Sound if !self.workspace.session_sound => {
                let patch = *self.designer.library.get(name).ok_or("Select a sound")?;
                self.designer.monitor = Default::default();
                self.designer.references.select(
                    changes::Target::Role(self.character.profile.id, self.workspace.role),
                    name,
                );
                self.workspace
                    .voice(&mut self.character.profile.instruments)
                    .select(name, patch);
            }
            Tab::Drums if !self.workspace.song_mapping => {
                let kit = DrumKit::register(storage::drum_kits::get(name)?)?;
                self.workspace.set_kit(kit);
                self.character.profile.instruments.drums = kit;
            }
            Tab::Sound => {
                let patch = *self.designer.library.get(name).ok_or("Select a sound")?;
                self.designer.monitor = Default::default();
                self.designer
                    .references
                    .select(changes::Target::Mixer(self.designer.target), name);
                let (_, target) = draft
                    .patches
                    .iter_mut()
                    .find(|(id, _)| *id == self.designer.target)
                    .ok_or("Select a synth")?;
                *target = patch;
            }
            Tab::Drums => {
                self.drums
                    .load(draft, storage::drum_kits::DIRECTORY, name)?;
            }
            Tab::Character => {
                self.character.profile = self.band.character(name)?;
                self.workspace.saved = Some(self.character.profile.clone());
                self.workspace
                    .set_kit(self.character.profile.instruments.drums);
            }
            Tab::Band => {
                self.band.load(storage::bands::DIRECTORY, name)?;
            }
            Tab::Song => return Err("Songs use project files".into()),
        }
        if tab == Tab::Sound {
            self.designer.linked_preview = true;
            if self.playing.is_some() {
                self.refresh_preview = true;
            } else if let Some(out) = output {
                self.update_sound_preview(out, None);
            }
        }
        self.refresh_preview |= tab != Tab::Sound;
        self.record(tab);
        if tab == Tab::Drums && self.workspace.song_mapping {
            self.refresh();
        }
        self.error.clear();
        self.message.clear();
        Ok(())
    }
}
