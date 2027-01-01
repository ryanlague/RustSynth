//! A vocal has a lead slot for band assignment, but takes its sound from the WAV.
use super::{DrumKit, InstrumentKind, Song, TrackType, egui};
use engine::storage::audio::{self, Stem};

pub(super) fn menu(ui: &mut egui::Ui) -> Option<String> {
    let mut selected = None;
    ui.menu_button("+ Vocal", |ui| {
        ui.weak("16-bit PCM WAV files in data/audio");
        match audio::files() {
            Ok(files) => {
                for file in files {
                    if ui.button(&file).clicked() {
                        selected = Some(file);
                        ui.close();
                    }
                }
            }
            Err(error) => {
                ui.label(error);
            }
        }
    });
    selected
}

pub(super) fn add_vocal(song: &mut Song, kit: DrumKit, file: String) -> Result<(), String> {
    let stem = Stem {
        file: file.into(),
        beat_zero_sec: 0.,
        trim_end_sec: None,
    };
    stem.check()?;
    super::add(song, TrackType::Single(InstrumentKind::LeadVoice), kit)?;
    let track = song.tracks.last_mut().unwrap();
    track.input = None;
    song.instruments.last_mut().unwrap().name =
        stem.file.trim_end_matches(".wav").replace('_', " ");
    track.audio = Some(stem);
    Ok(())
}

pub(super) fn timing(ui: &mut egui::Ui, stem: &mut Stem) -> Result<bool, String> {
    ui.label(format!("WAV recording · {}", stem.file));
    let mut candidate = stem.clone();
    ui.horizontal_wrapped(|ui| -> Result<(), String> {
        ui.label("First beat");
        ui.add(
            egui::DragValue::new(&mut candidate.beat_zero_sec)
                .speed(0.001)
                .range(0.0..=f64::MAX)
                .suffix(" s"),
        )
        .on_hover_text("Time in the file that lines up with the start of the song");
        let mut trim = candidate.trim_end_sec.is_some();
        if ui.checkbox(&mut trim, "Trim end").changed() {
            candidate.trim_end_sec = if trim {
                Some(candidate.duration_sec()?)
            } else {
                None
            };
        }
        if let Some(end) = candidate.trim_end_sec.as_mut() {
            ui.add(egui::DragValue::new(end).speed(0.001).suffix(" s"))
                .on_hover_text("Stop at this timestamp in the file");
        }
        Ok(())
    })
    .inner?;
    if candidate == *stem {
        return Ok(false);
    }
    candidate.check()?;
    *stem = candidate;
    Ok(true)
}

#[test]
fn add_vocal_checks_the_file_before_changing_the_song() {
    let mut song = super::blank(44100);
    assert!(add_vocal(&mut song, DrumKit::default(), "missing.wav".into()).is_err());
    assert_eq!(song.tracks.len(), 1);
    add_vocal(&mut song, DrumKit::default(), "twinkle_vocal.wav".into()).unwrap();
    song.validate().unwrap();
    assert!(song.tracks[1].input.is_none());
    assert!(
        song.tracks[1]
            .audio
            .as_ref()
            .unwrap()
            .duration_sec()
            .unwrap()
            > 125.3
    );
}
