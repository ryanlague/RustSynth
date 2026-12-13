//! The header actions operate only on the active tab's data.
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
            Self::Main => Some(("data/mixers", ".json")),
            Self::Edit(Tab::Song) => Some((config::PROJECT_DIRECTORY, config::PROJECT_FILE_SUFFIX)),
            _ => None,
        }
    }
}

pub(super) struct FileDialog {
    operation: Operation,
    page: Page,
    value: String,
    choices: Vec<String>,
}

fn files_in(dir: &str, suffix: &str) -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{dir}: {e}")),
    };
    let mut names = vec![];
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if let Some(name) = entry
            .file_name()
            .to_str()
            .and_then(|f| f.strip_suffix(suffix))
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

impl FileDialog {
    fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        let title = format!("{} {}", self.operation.label(), self.page.item());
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
                        ui.selectable_value(&mut self.value, format!("{dir}/{name}{suffix}"), name);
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
            ui.label("Name");
        }
        if saving || file.is_some() {
            ui.add(egui::TextEdit::singleline(&mut self.value).desired_width(f32::INFINITY));
        }
        if saving {
            let exists = if file.is_some() {
                std::path::Path::new(self.value.trim()).exists()
            } else {
                self.choices
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(self.value.trim()))
            };
            if exists {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "This name already exists. Choose a new name to keep the original.",
                );
            }
        } else {
            ui.weak(match self.page {
                Page::Main => "Replace mixer routing and levels. The song stays open.",
                Page::Edit(Tab::Song) => "Loading replaces the current session and discards unsaved edits.",
                Page::Edit(Tab::Sound) => "Apply to the selected session synth.",
                Page::Edit(Tab::Drums) => "Replace the selected mapping and audition kit, or create a drum track if needed.",
                Page::Edit(Tab::Character) => "Replace the character draft. The band stays unchanged.",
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

impl SynthApp {
    pub(super) fn open_files(&mut self, operation: Operation) {
        self.release_all();
        self.project_message.clear();
        self.project_error = false;
        let items = match self.page {
            Page::Audio => return,
            Page::Edit(tab) if tab != Tab::Song => self.editor.library_items(tab),
            page => {
                let (dir, suffix) = page.files().unwrap();
                let path = if page == Page::Main {
                    &self.mixer_path
                } else {
                    &self.project_path
                };
                files_in(dir, suffix).map(|names| (names, path.clone()))
            }
        };
        match items {
            Ok((choices, mut value)) => {
                if operation == Operation::Load && self.page.files().is_none() {
                    value.clear();
                }
                self.file_dialog = Some(FileDialog {
                    operation,
                    page: self.page,
                    choices,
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
            (Page::Main, Operation::Save) => self.mixer.config.save_profile(value)?,
            (Page::Main, Operation::Load) => self.load_mixer_profile(value)?,
            (Page::Edit(Tab::Song), Operation::Save) => {
                self.editor
                    .draft
                    .as_ref()
                    .ok_or("No song open")?
                    .song
                    .write(value)?;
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
            Page::Edit(Tab::Song) => self.project_path = value.into(),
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
