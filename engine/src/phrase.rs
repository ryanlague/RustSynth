//! A bounded pronunciation pattern. Position comes from the track, never wall time.
use crate::{
    config::MAX_SYLLABLES,
    syllable::{Articulation, Syllable},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhrasePlayback {
    #[default]
    Sequential,
    Random,
    Shuffle,
    PingPong,
}

impl PhrasePlayback {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sequential => "Sequential",
            Self::Shuffle => "Shuffle",
            Self::Random => "Random",
            Self::PingPong => "Ping-pong",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedPhrase", into = "SavedPhrase")]
pub struct Phrase {
    steps: [Syllable; MAX_SYLLABLES],
    len: u8,
    pub playback: PhrasePlayback,
}

#[derive(Serialize, Deserialize)]
struct SavedPhrase {
    #[serde(default)]
    playback: PhrasePlayback,
    syllables: Vec<Syllable>,
}

impl TryFrom<SavedPhrase> for Phrase {
    type Error = String;
    fn try_from(value: SavedPhrase) -> Result<Self, String> {
        let first = *value
            .syllables
            .first()
            .ok_or("A phrase needs at least one syllable")?;
        let mut phrase = Self::new(first);
        phrase.playback = value.playback;
        for step in value.syllables.into_iter().skip(1) {
            phrase.insert(phrase.steps().len(), step)?;
        }
        phrase.validate()?;
        Ok(phrase)
    }
}

impl From<Phrase> for SavedPhrase {
    fn from(p: Phrase) -> Self {
        Self {
            playback: p.playback,
            syllables: p.steps().to_vec(),
        }
    }
}

impl PartialEq for Phrase {
    fn eq(&self, rhs: &Self) -> bool {
        self.playback == rhs.playback && self.steps() == rhs.steps()
    }
}

impl Phrase {
    pub fn new(first: Syllable) -> Self {
        Self {
            steps: [first; MAX_SYLLABLES],
            len: 1,
            playback: Default::default(),
        }
    }
    pub fn steps(&self) -> &[Syllable] {
        &self.steps[..self.len as usize]
    }
    pub fn steps_mut(&mut self) -> &mut [Syllable] {
        &mut self.steps[..self.len as usize]
    }

    pub fn insert(&mut self, index: usize, step: Syllable) -> Result<(), String> {
        let len = self.steps().len();
        if len == MAX_SYLLABLES {
            return Err(format!("Phrases support at most {MAX_SYLLABLES} syllables"));
        }
        if index > len {
            return Err("Invalid syllable position".into());
        }
        self.steps.copy_within(index..len, index + 1);
        self.steps[index] = step;
        self.len += 1;
        Ok(())
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        let len = self.steps().len();
        if len == 1 {
            return Err("Keep at least one syllable".into());
        }
        if index >= len {
            return Err("Invalid syllable position".into());
        }
        self.steps.copy_within(index + 1..len, index);
        self.len -= 1;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self
            .steps()
            .iter()
            .any(|s| !Articulation::DURATION.contains(&s.transition_ms))
        {
            return Err("Syllable transitions must be 20–150 ms".into());
        }
        Ok(())
    }

    pub fn cycle_len(&self) -> usize {
        let n = self.steps().len();
        if self.playback == PhrasePlayback::PingPong && n > 1 {
            2 * (n - 1)
        } else {
            n
        }
    }

    /// Stable across sample rates, CPU architectures, seeks and changes of player.
    pub fn index(&self, track: u8, group: usize) -> usize {
        let n = self.len as usize;
        if n == 1 {
            return 0;
        }
        match self.playback {
            PhrasePlayback::Sequential => group % n,
            PhrasePlayback::PingPong => {
                let period = self.cycle_len();
                let i = group % period;
                i.min(period - i)
            }
            PhrasePlayback::Random => draw(track, group, 0, n),
            PhrasePlayback::Shuffle => {
                let mut order = [0u8; MAX_SYLLABLES];
                for i in 0..n {
                    let j = draw(track, group / n, i, i + 1);
                    order[i] = order[j];
                    order[j] = i as u8;
                }
                order[group % n] as usize
            }
        }
    }
}

// SplitMix64 with explicit integer widths. No shared RNG state in the audio callback.
fn draw(track: u8, cycle: usize, draw: usize, upper: usize) -> usize {
    let key = (u64::from(track) << 56) ^ ((cycle as u64) << 8) ^ draw as u64;
    let mut z = key.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((z ^ (z >> 31)) % upper as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syllable::Vowel;

    fn pattern() -> Phrase {
        let mut p = Phrase::new(Syllable::from_formants(Default::default()));
        for vowel in [Vowel::Ee, Vowel::Oo] {
            p.insert(
                p.steps().len(),
                Syllable {
                    vowel,
                    ..p.steps()[0]
                },
            )
            .unwrap();
        }
        p
    }

    #[test]
    fn order_is_reproducible_without_replaying_prior_notes() {
        let mut p = pattern();
        let indices = |p: Phrase| (0..7).map(|i| p.index(1, i)).collect::<Vec<_>>();
        assert_eq!(indices(p), [0, 1, 2, 0, 1, 2, 0]);
        p.playback = PhrasePlayback::PingPong;
        assert_eq!(indices(p), [0, 1, 2, 1, 0, 1, 2]);
        for order in [PhrasePlayback::Shuffle, PhrasePlayback::Random] {
            p.playback = order;
            let restored: Phrase =
                serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
            for cycle in 0..50 {
                let mut block = [0, 0, 0];
                for (i, v) in block.iter_mut().enumerate() {
                    *v = p.index(7, cycle * 3 + i);
                    assert!(*v < 3);
                    assert_eq!(*v, restored.index(7, cycle * 3 + i));
                }
                if order == PhrasePlayback::Shuffle {
                    block.sort();
                    assert_eq!(block, [0, 1, 2]);
                }
            }
        }
    }

    #[test]
    fn editing_and_json_enforce_the_same_bounds() {
        let mut p = pattern();
        let old = p;
        p.remove(1).unwrap();
        p.insert(1, old.steps()[1]).unwrap();
        assert_eq!(p, old);
        p.remove(0).unwrap();
        p.remove(0).unwrap();
        assert!(p.remove(0).is_err());
        p.playback = PhrasePlayback::PingPong;
        assert_eq!(p.index(8, usize::MAX), 0);
        assert_eq!(p.cycle_len(), 1);
        let step = p.steps()[0];
        for i in 1..MAX_SYLLABLES {
            p.insert(i, step).unwrap();
        }
        assert!(p.insert(0, step).is_err());
        assert_eq!(
            serde_json::from_value::<Phrase>(serde_json::json!(p)).unwrap(),
            p
        );
        for steps in [
            vec![],
            vec![step; MAX_SYLLABLES + 1],
            vec![Syllable {
                transition_ms: 0,
                ..step
            }],
        ] {
            assert!(
                serde_json::from_value::<Phrase>(serde_json::json!({"syllables":steps})).is_err()
            );
        }
    }
}
