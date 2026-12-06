/// Invalid audio parameters rejected without interrupting playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    InvalidFrequency,
    InvalidSampleRate,
}

impl AudioError {
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidFrequency => {
                "Invalid note frequency: expected a finite value greater than zero. Previous audio settings were kept."
            }
            Self::InvalidSampleRate => {
                "Invalid sample rate: expected a value greater than zero. Audio was skipped until a valid rate is supplied."
            }
        }
    }

    pub(crate) fn validate(frequency: f64, sample_rate: u32) -> Result<(), Self> {
        if sample_rate == 0 {
            return Err(Self::InvalidSampleRate);
        }
        if !frequency.is_finite() || frequency <= 0.0 {
            return Err(Self::InvalidFrequency);
        }
        Ok(())
    }
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for AudioError {}
