//! Store active layers only. Upgrade older single-waveform and A/B patches on read.
use super::{OscillatorBank, OscillatorMix, OscillatorSettings};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use serde_json::Value;

impl Serialize for OscillatorBank {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Fields<'a> {
            oscillators: &'a [OscillatorSettings],
            #[serde(skip_serializing_if = "Option::is_none")]
            oscillator_mix: Option<OscillatorMix>,
        }
        Fields {
            oscillators: self.active(),
            oscillator_mix: (self.mix != OscillatorMix::default()).then_some(self.mix),
        }
        .serialize(s)
    }
}

#[derive(Deserialize)]
struct Fields {
    waveform: Option<String>,
    oscillators: Option<Value>,
    oscillator_mix: Option<OscillatorMix>,
}

impl<'de> Deserialize<'de> for OscillatorBank {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fields = Fields::deserialize(d)?;
        fields.into_bank().map_err(D::Error::custom)
    }
}

impl Fields {
    fn into_bank(self) -> Result<OscillatorBank, String> {
        let layers = match (self.waveform, self.oscillators) {
            (None, Some(Value::Array(layers))) => layers,
            (Some(wave), None) => vec![serde_json::json!({"waveform": wave})],
            (Some(wave), Some(pair)) => legacy_pair(wave, pair)?,
            _ => return Err("Expected an oscillator list or a legacy waveform patch".into()),
        };
        let mut mix = OscillatorMix::default();
        let mut settings = Vec::new();
        let standalone = layers.len() == 1;
        for layer in layers {
            if layer["waveform"] == "Piano" {
                let piano = expand_piano(layer, standalone)?;
                mix = piano.oscillator_mix;
                settings.extend(piano.oscillators);
            } else {
                settings.push(serde_json::from_value(layer).map_err(|e| e.to_string())?);
            }
            if settings.len() > super::MAX_OSCILLATORS {
                return Err(format!(
                    "At most {} oscillators per voice",
                    super::MAX_OSCILLATORS
                ));
            }
        }
        let mut settings = settings.into_iter();
        let mut bank = OscillatorBank::new(settings.next().ok_or("Keep at least one oscillator")?);
        bank.mix = self.oscillator_mix.unwrap_or(mix);
        for layer in settings {
            bank.add(layer)?;
        }
        bank.validate()?;
        Ok(bank)
    }
}

fn legacy_pair(wave: String, pair: Value) -> Result<Vec<Value>, String> {
    let mut a = pair["a"]
        .as_object()
        .cloned()
        .ok_or("Missing oscillator A")?;
    a.insert("waveform".into(), wave.into());
    let mut layers = vec![Value::Object(a)];
    if let Some(b) = pair.get("b").filter(|b| !b.is_null()) {
        let mut tuning = b
            .get("tuning")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        tuning
            .as_object_mut()
            .ok_or("Invalid oscillator B tuning")?
            .insert("waveform".into(), b["waveform"].clone());
        layers.push(tuning);
    }
    Ok(layers)
}

#[derive(Deserialize)]
struct PianoPatch {
    oscillator_mix: OscillatorMix,
    oscillators: Vec<OscillatorSettings>,
}

// The catalog may itself be loading, so read the bundled layers directly.
fn expand_piano(mut layer: Value, standalone: bool) -> Result<PianoPatch, String> {
    #[derive(Deserialize)]
    struct File {
        settings: PianoPatch,
    }

    layer["waveform"] = "Sine".into();
    let old: OscillatorSettings = serde_json::from_value(layer).map_err(|e| e.to_string())?;
    old.validate()?;
    let file: File = serde_json::from_str(include_str!("../../../data/sounds/acoustic_piano.json"))
        .map_err(|e| e.to_string())?;
    let mut piano = file.settings;
    let level = old.level / OscillatorSettings::MAX_LEVEL;
    if standalone {
        // Apply the old volume after normalization so a quiet piano stays quiet.
        piano.oscillator_mix.gain *= level;
        piano.oscillator_mix.decay_per_khz *= old.ratio() as f32;
    }
    for partial in &mut piano.oscillators {
        partial.octave = old.octave;
        partial.detune_cents = old.detune_cents;
        if !standalone {
            partial.level *= level;
        }
    }
    Ok(piano)
}
