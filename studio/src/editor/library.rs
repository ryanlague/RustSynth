//! Named items belong to the active editor. Songs and mixer profiles use files instead.
use super::*;

impl Editor {
    pub fn library_items(&mut self, tab: Tab) -> Result<(Vec<String>, String), String> {
        let draft = self.draft.as_ref().ok_or("No active editor")?;
        let (names, selected) = match tab {
            Tab::Sound => {
                self.designer.library = sounds::read(sounds::SOUNDS)?;
                let sound = draft.settings(self.designer.target);
                let name = self
                    .designer
                    .library
                    .iter()
                    .find(|(_, s)| Some(**s) == sound)
                    .map(|(n, _)| n.clone());
                (self.designer.library.keys().cloned().collect(), name)
            }
            Tab::Drums => (
                drums::Drums::names()?,
                self.drums.current(&draft.song).map(|i| i.name.clone()),
            ),
            Tab::Character => (self.band.character_names()?, self.character.custom_name()),
            Tab::Band => (band::Band::lineup_names()?, Some(self.band.name.clone())),
            Tab::Song => return Err("Songs use project files".into()),
        };
        Ok((names, selected.unwrap_or_default()))
    }

    pub fn save_item(&mut self, tab: Tab, name: &str) -> Result<(), String> {
        let draft = self.draft.as_ref().ok_or("No active editor")?;
        match tab {
            Tab::Sound => {
                let patch = draft
                    .settings(self.designer.target)
                    .ok_or("Select a synth")?;
                self.designer.library = sounds::save(sounds::SOUNDS, name, patch)?;
            }
            Tab::Drums => self.drums.save(draft, drums::KITS, name)?,
            Tab::Character => {
                self.character.save(figurine::profiles::PATH, name)?;
                self.band.refresh()?;
            }
            Tab::Band => self.band.save(band::BANDS, name)?,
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
        let previous = draft.clone();
        match tab {
            Tab::Sound => {
                let patch = *self.designer.library.get(name).ok_or("Select a sound")?;
                let (_, target) = draft
                    .patches
                    .iter_mut()
                    .find(|(id, _)| *id == self.designer.target)
                    .ok_or("Select a synth")?;
                *target = patch;
                if let Some(out) = output {
                    out.update_sounds(&draft.patches, patch);
                }
            }
            Tab::Drums => {
                self.drums.load(draft, drums::KITS, name)?;
                Self::stop(output);
            }
            Tab::Character => {
                self.character.profile = self.band.character(name)?;
                Self::stop(output);
            }
            Tab::Band => {
                self.band.load(band::BANDS, name)?;
                Self::stop(output);
            }
            Tab::Song => return Err("Songs use project files".into()),
        }
        if *draft != previous {
            Self::push_history(&mut self.history, previous);
            self.redo.clear();
            self.dirty = true;
            self.refresh();
        }
        self.error.clear();
        self.message.clear();
        Ok(())
    }
}
