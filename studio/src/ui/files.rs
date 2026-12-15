//! The song picker is global. Save and Load follow the active tab.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Save,
    Load,
}

impl Operation {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::Load => "Load",
        }
    }
}

impl Page {
    fn item(self) -> &'static str {
        match self {
            Self::Main => "mixer profile",
            Self::Edit(Tab::Song) => "song",
            Self::Edit(Tab::Sound) => "sound",
            Self::Edit(Tab::Drums) => "drum kit",
            Self::Edit(Tab::Character) => "character",
            Self::Edit(Tab::Band) => "band",
            Self::Audio => unreachable!("Audio settings have no file actions"),
        }
    }
    fn files(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Main => Some((mixers::DIRECTORY, ".json")),
            Self::Edit(Tab::Song) => Some((songs::DIRECTORY, config::PROJECT_FILE_SUFFIX)),
            _ => None,
        }
    }
}

pub(super) struct FileDialog {
    operation: Operation,
    page: Page,
    value: String,
    choices: Vec<String>,
    confirm_switch: bool,
}

impl FileDialog {
    fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        if self.confirm_switch {
            ui.heading(format!("Switch to {}?", song_title(&self.value)));
            ui.label("Switching songs replaces the current session. Unsaved song edits, recordings and session sounds will be lost. Your character stays open.");
            return ui
                .horizontal(|ui| {
                    let switch = ui.button("Switch song").clicked();
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    switch
                })
                .inner;
        }
        let mut title = format!("{} {}", self.operation.label(), self.page.item());
        ui.heading(match self.page {
            Page::Main => "Mixer profile",
            Page::Edit(Tab::Song) => "Song file",
            Page::Edit(Tab::Sound) => "Sound library",
            Page::Edit(Tab::Drums) => "Drum kit library",
            Page::Edit(Tab::Character) => "Character library",
            Page::Edit(Tab::Band) => "Band library",
            Page::Audio => unreachable!(),
        });
        ui.separator();
        let file = self.page.files();
        let saving = self.operation == Operation::Save;
        if let Some((dir, suffix)) = file {
            let label = if self.page == Page::Main {
                "Browse mixer profiles"
            } else {
                "Browse songs"
            };
            egui::ComboBox::from_id_salt("browse")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    if self.choices.is_empty() {
                        ui.weak("No files found");
                    }
                    for name in &self.choices {
                        let path = if self.page == Page::Main {
                            format!("{dir}/{name}{suffix}")
                        } else {
                            songs::default_path(name)
                        };
                        ui.selectable_value(&mut self.value, path, name);
                    }
                });
            ui.label("File path");
        } else if !saving {
            if self.choices.is_empty() {
                ui.weak(format!("No saved {}s yet.", self.page.item()));
            }
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for name in &self.choices {
                        ui.selectable_value(&mut self.value, name.clone(), name);
                    }
                });
        } else {
            if self.page == Page::Edit(Tab::Sound) {
                egui::ComboBox::from_id_salt("replace_sound")
                    .selected_text("Replace an existing sound…")
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.value, String::new(), "New sound");
                        for name in &self.choices {
                            ui.selectable_value(&mut self.value, name.clone(), name);
                        }
                    });
            }
            ui.label("Name");
        }
        if saving || file.is_some() {
            ui.add(egui::TextEdit::singleline(&mut self.value).desired_width(f32::INFINITY));
        }
        if saving && self.page == Page::Edit(Tab::Sound) {
            ui.weak("Save a reusable copy. This does not save the character.");
        }
        if saving {
            let exists = if file.is_some() {
                std::path::Path::new(self.value.trim()).exists()
            } else {
                self.choices
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(self.value.trim()))
            };
            if self.page == Page::Edit(Tab::Sound) {
                title = if exists {
                    "Replace sound"
                } else {
                    "Save new sound"
                }
                .into();
            }
            if exists {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "This name already exists. Choose a new name to keep the original.",
                );
            }
        } else {
            ui.weak(match self.page {
                Page::Main => "Replace mixer routing and levels. The song stays open.",
                Page::Edit(Tab::Song) => {
                    "Loading replaces the current session and discards unsaved edits."
                }
                Page::Edit(Tab::Sound) => "Apply to the selected sound target.",
                Page::Edit(Tab::Drums) => "Load the selected drum kit into the current editor.",
                Page::Edit(Tab::Character) => {
                    "Replace the character draft. The band stays unchanged."
                }
                Page::Edit(Tab::Band) => "Replace the lineup and redistribute the current song.",
                Page::Audio => unreachable!(),
            });
        }
        ui.add_space(8.);
        ui.horizontal(|ui| {
            let submit = ui
                .add_enabled(!self.value.trim().is_empty(), egui::Button::new(title))
                .clicked();
            if ui.button("Cancel").clicked() {
                ui.close();
            }
            submit
        })
        .inner
    }
}

fn song_title(path: &str) -> std::borrow::Cow<'_, str> {
    std::path::Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
}

impl SynthApp {
    pub(super) fn song_picker(&mut self, ui: &mut egui::Ui) {
        let mut choice = None;
        let response = egui::ComboBox::from_id_salt("studio_song")
            .width(ui.available_width().min(190.))
            .truncate()
            .selected_text(format!("Song · {}", song_title(&self.project_path)))
            .show_ui(ui, |ui| {
                // Read the directory once per opening, including newly saved songs.
                match self.song_choices.get_or_insert_with(songs::file_names) {
                    Err(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error.as_str());
                    }
                    Ok(names) if names.is_empty() => {
                        ui.weak("No songs found");
                    }
                    Ok(names) => {
                        let current = song_title(&self.project_path);
                        for name in names.iter() {
                            if ui
                                .selectable_label(current == name.as_str(), name)
                                .clicked()
                            {
                                choice = Some(songs::default_path(name));
                                ui.close();
                            }
                        }
                    }
                }
            });
        response.response.on_hover_text(&self.project_path);
        if response.inner.is_none() {
            self.song_choices = None;
        }
        if let Some(path) = choice {
            self.switch_song(path);
        }
    }

    fn switch_song(&mut self, path: String) {
        self.release_all();
        self.project_message.clear();
        self.project_error = false;
        // The live mixer may have new recordings outside the editor's draft.
        if self.page == Page::Main
            || self.editor.song_changed()
            || self.editor.dirty
            || path == self.project_path
        {
            self.file_dialog = Some(FileDialog {
                operation: Operation::Load,
                page: Page::Edit(Tab::Song),
                value: path,
                choices: Vec::new(),
                confirm_switch: true,
            });
        } else if let Err(error) = self.load_project(&path) {
            self.project_error = true;
            self.project_message = format!("Load failed: {error}");
        }
    }

    pub(super) fn open_files(&mut self, operation: Operation) {
        self.open_page_files(operation, self.page);
    }
    pub(super) fn open_page_files(&mut self, operation: Operation, page: Page) {
        self.release_all();
        self.project_message.clear();
        self.project_error = false;
        let items = match page {
            Page::Audio => return,
            Page::Edit(tab) if tab != Tab::Song => self.editor.library_items(tab),
            page => {
                let path = if page == Page::Main {
                    &self.mixer_path
                } else {
                    &self.project_path
                };
                (if page == Page::Main {
                    mixers::names()
                } else {
                    songs::file_names()
                })
                .map(|names| (names, path.clone()))
            }
        };
        match items {
            Ok((choices, mut value)) => {
                if page == Page::Edit(Tab::Sound)
                    || (operation == Operation::Load && page.files().is_none())
                {
                    value.clear();
                }
                self.file_dialog = Some(FileDialog {
                    operation,
                    page,
                    choices,
                    confirm_switch: false,
                    value,
                });
            }
            Err(e) => {
                self.project_message = e;
                self.project_error = true;
            }
        }
    }

    fn submit_file(&mut self, dialog: &FileDialog) -> Result<(), String> {
        let value = dialog.value.trim();
        match (dialog.page, dialog.operation) {
            (Page::Main, Operation::Save) => mixers::write(value, &self.mixer.config)?,
            (Page::Main, Operation::Load) => self.load_mixer_profile(value)?,
            (Page::Edit(Tab::Song), Operation::Save) => {
                let draft = self.editor.draft.as_ref().ok_or("No song open")?;
                songs::write(value, &draft.song)?;
                self.editor.mark_song_saved();
            }
            (Page::Edit(Tab::Song), Operation::Load) => self.load_project(value)?,
            (Page::Edit(tab), Operation::Save) => self.editor.save_item(tab, value)?,
            (Page::Edit(tab), Operation::Load) => {
                self.editor
                    .load_item(tab, value, self.audio_output.as_ref())?
            }
            (Page::Audio, _) => unreachable!(),
        }
        match dialog.page {
            Page::Main => self.mixer_path = value.into(),
            Page::Edit(Tab::Song) if dialog.operation == Operation::Save => {
                self.project_path = value.into()
            }
            _ => {}
        }
        if self.pending_load.is_none() {
            let verb = if dialog.operation == Operation::Save {
                "Saved"
            } else {
                "Loaded"
            };
            self.project_message = format!("{verb} {} · {value}", dialog.page.item());
        }
        self.project_error = false;
        Ok(())
    }

    pub(super) fn file_modal(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::new("file_dialog")).show(ctx, |ui| {
            ui.set_width(440.);
            let submit = ui
                .add_enabled_ui(self.pending_load.is_none(), |ui| dialog.controls(ui))
                .inner;
            if self.project_error {
                ui.colored_label(ui.visuals().error_fg_color, &self.project_message);
            }
            submit
        });
        let mut close = modal.should_close();
        if modal.inner {
            match self.submit_file(&dialog) {
                Ok(()) => close = self.pending_load.is_none(),
                Err(e) => {
                    self.project_error = true;
                    self.project_message = format!("{} failed: {e}", dialog.operation.label());
                }
            }
        }
        if !close {
            self.file_dialog = Some(dialog);
        } else {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
    }
}
