//! A stem uses the transport's frame position, including on seek and wrap.
//! Only metadata travels over the wire. PCM is prepared outside the callback.
use super::file_system;
use serde::{Deserialize, Serialize};
use std::{fs::File, io::BufReader, sync::Arc};

pub const DIRECTORY: &str = "data/audio";

pub fn files() -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(file_system::directory(DIRECTORY)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if let Some(name) = entry.file_name().to_str()
            && name.ends_with(".wav")
        {
            files.push(name.to_owned());
        }
    }
    files.sort_unstable();
    Ok(files)
}

struct Clip {
    reader: hound::WavReader<BufReader<File>>,
    frames: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stem {
    pub file: Arc<str>,
    #[serde(default)]
    pub beat_zero_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_end_sec: Option<f64>,
}

impl Stem {
    pub fn validate(&self) -> Result<(), String> {
        let name = self.file.strip_suffix(".wav").unwrap_or_default();
        if name.is_empty()
            || name.len() > crate::config::MAX_LIBRARY_NAME_BYTES
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("Use a WAV filename in data/audio, without directories".into());
        }
        if !self.beat_zero_sec.is_finite()
            || self.beat_zero_sec < 0.
            || self
                .trim_end_sec
                .is_some_and(|end| !end.is_finite() || end <= self.beat_zero_sec)
        {
            return Err(format!("Invalid recording bounds for {}", self.file));
        }
        Ok(())
    }

    pub fn duration_sec(&self) -> Result<f64, String> {
        let reader = self.open()?.reader;
        Ok(f64::from(reader.duration()) / f64::from(reader.spec().sample_rate))
    }

    pub fn check(&self) -> Result<(), String> {
        self.open().map(|_| ())
    }

    fn open(&self) -> Result<Clip, String> {
        self.validate()?;
        self.open_wav()
            .map_err(|e| format!("Recording {}: {e}", self.file))
    }

    fn open_wav(&self) -> Result<Clip, Box<dyn std::error::Error>> {
        let path = file_system::directory(DIRECTORY).join(&*self.file);
        if !path.symlink_metadata()?.is_file() {
            return Err("expected a regular file".into());
        }
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        if spec.sample_format != hound::SampleFormat::Int
            || spec.bits_per_sample != 16
            || !matches!(spec.channels, 1 | 2)
            || !(1..=crate::config::MAX_PROJECT_SAMPLE_RATE).contains(&spec.sample_rate)
        {
            return Err("expected mono or stereo 16-bit PCM WAV".into());
        }
        let hz = f64::from(spec.sample_rate);
        let start = (self.beat_zero_sec * hz).round() as u32;
        let end = self
            .trim_end_sec
            .map_or(reader.duration(), |t| (t * hz).round() as u32);
        if start >= end || end > reader.duration() {
            return Err("recording bounds outside the file".into());
        }
        if end - start > crate::config::MAX_STEM_FRAMES {
            return Err("recording exceeds the decoded frame limit".into());
        }
        // Seeking beyond EOF succeeds, so also verify the data chunk's byte count.
        reader.seek(reader.duration() - 1)?;
        for sample in reader.samples::<i16>().take(spec.channels.into()) {
            sample?;
        }
        reader.seek(start)?;
        Ok(Clip {
            reader,
            frames: end - start,
        })
    }

    pub(crate) fn prepare(&self, rate: u32, budget: &mut u32) -> Result<Recording, String> {
        let Clip { mut reader, frames } = self.open()?;
        *budget = budget
            .checked_sub(frames)
            .ok_or("Assigned recordings exceed the audio memory budget")?;
        let spec = reader.spec();
        let pcm = Self::decode(&mut reader, frames)
            .map_err(|e| format!("Recording {}: {e}", self.file))?;
        Ok(Recording {
            stem: self.clone(),
            pcm,
            step: f64::from(spec.sample_rate) / f64::from(rate),
        })
    }

    fn decode(
        reader: &mut hound::WavReader<impl std::io::Read>,
        frames: u32,
    ) -> Result<Vec<i16>, Box<dyn std::error::Error>> {
        let spec = reader.spec();
        let mut samples = reader.samples::<i16>();
        let mut pcm = Vec::with_capacity(frames as usize);
        // Like the existing synth channels, each mixer source is mono.
        for _ in 0..frames {
            let left = samples.next().ok_or("incomplete WAV")??;
            pcm.push(if spec.channels == 1 {
                left
            } else {
                let right = samples.next().ok_or("incomplete stereo frame")??;
                ((i32::from(left) + i32::from(right)) / 2) as i16
            });
        }
        Ok(pcm)
    }
}

pub(crate) struct Recording {
    pub stem: Stem,
    pcm: Vec<i16>,
    step: f64,
}
impl Recording {
    pub fn sample(&self, frame: usize) -> f64 {
        let at = frame as f64 * self.step;
        let index = at as usize;
        let Some(&left) = self.pcm.get(index) else {
            return 0.;
        };
        let right = self.pcm.get(index + 1).copied().unwrap_or(0);
        (f64::from(left) + (f64::from(right) - f64::from(left)) * at.fract()) / 32768.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{instrument_set::InstrumentSet, song::Song, storage::songs, tempo::TempoMap};

    #[test]
    fn recording_must_be_local_and_bounded() {
        let mut stem = Stem {
            file: "test.wav".into(),
            beat_zero_sec: 0.1,
            trim_end_sec: Some(1.),
        };
        assert!(stem.validate().is_ok());
        for path in [
            "../test.wav",
            "/test.wav",
            "sub/test.wav",
            "test.mp3",
            ".wav",
        ] {
            stem.file = path.into();
            assert!(stem.validate().is_err());
        }
        stem.file = "test.wav".into();
        for end in [0., 0.1, f64::NAN] {
            stem.trim_end_sec = Some(end);
            assert!(stem.validate().is_err());
        }
    }

    #[test]
    fn stereo_downmix_and_resampling_are_frame_based() {
        let mut data = std::io::Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(
            &mut data,
            hound::WavSpec {
                channels: 2,
                sample_rate: 24000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for x in [16384i16, 32766, -20000, 20000] {
            writer.write_sample(x).unwrap();
        }
        writer.finalize().unwrap();
        data.set_position(0);
        let mut reader = hound::WavReader::new(data).unwrap();
        let pcm = Stem::decode(&mut reader, 2).unwrap();
        assert_eq!(pcm, [24575, 0]);
        let recording = Recording {
            stem: Stem {
                file: "stereo.wav".into(),
                beat_zero_sec: 0.,
                trim_end_sec: None,
            },
            pcm,
            step: 0.5,
        };
        assert_eq!(recording.sample(1), recording.sample(0) / 2.);
        assert_eq!(recording.sample(4), 0.);
    }

    #[test]
    fn twinkle_keeps_only_metadata_on_the_wire_and_seeks_the_recording() {
        let song = songs::get("twinkle").unwrap();
        let bytes = song.to_bytes().unwrap();
        assert!(bytes.len() < 256 * 1024);
        let restored = Song::from_bytes(&bytes).unwrap();
        assert_eq!(restored.tracks[0].audio, song.tracks[0].audio);
        assert_eq!(restored.playable_tracks().count(), 5);
        let rate = 24000;
        let track = &restored.tracks[0];
        let stem = track.audio.as_ref().unwrap();
        let mut budget = crate::config::MAX_STEM_FRAMES;
        let recording = stem.prepare(rate, &mut budget).unwrap();
        assert_eq!(recording.pcm.len(), (12530 - 31) * 240);
        let mut player = restored
            .prepare_playback(&[1], rate, InstrumentSet::default())
            .unwrap();
        let clock = TempoMap::new(&song.tempo_changes);
        assert_eq!(player.next_sample(), 0.);
        player.start_at_beat(0.);
        for beat in [0., 8., 128., 217.99] {
            player.seek_preview_beat(beat);
            let start = clock.sample_at(beat, song.settings.bpm, rate);
            for n in start..start + 5000 {
                let expected = recording.sample(n % clock.length_samples(song.settings, rate))
                    as f32
                    * track.volume;
                assert!(
                    (player.next_sample() - expected).abs() < 0.00001,
                    "frame {n}"
                );
            }
        }
    }

    #[test]
    fn unassigned_players_do_not_need_to_decode_the_vocal() {
        let mut song = songs::get("twinkle").unwrap();
        song.tracks[0].audio.as_mut().unwrap().file = "missing.wav".into();
        let prepare = |id| song.prepare_playback(&[id], 44100, InstrumentSet::default());
        assert!(prepare(2).is_ok());
        assert!(prepare(1).err().unwrap().contains("missing.wav"));
        song.tracks[0].events = song.tracks[1].events.clone();
        assert!(song.validate().is_err());
    }
}
