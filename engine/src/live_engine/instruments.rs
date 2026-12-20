//! Dense iteration over installed instruments and direct lookup by MIDI-sized ID.
use super::{Instrument, InstrumentSet, LoopMonitor, Song, Synth, config};

pub(super) struct Instruments {
    // Studio sends preallocated boxes. Adding one must not allocate on the audio thread.
    #[allow(clippy::vec_box)]
    entries: Vec<Box<Instrument>>,
    indices: [u8; config::NOTE_ID_COUNT],
    live: bool,
}

impl Instruments {
    pub fn new(live: bool, count: usize) -> Self {
        Self {
            entries: Vec::with_capacity(if live { config::NOTE_ID_COUNT } else { count }),
            indices: [0; config::NOTE_ID_COUNT],
            live,
        }
    }

    /// The keyboard can select any instrument, even one with no recorded tracks.
    pub fn studio(
        song: &Song,
        sounds: Option<&InstrumentSet>,
        monitor: &LoopMonitor,
        rate: u32,
    ) -> Self {
        if let Some(scopes) = &monitor.scopes {
            scopes.lock().unwrap().clear();
        }
        let mut kit = None;
        let mut bank = Self::new(true, song.instruments.len());
        for slot in &song.instruments {
            let mut instrument = Instrument::from_slot(slot, sounds, &mut kit, true);
            monitor.attach_scope(&mut instrument, rate);
            bank.insert(instrument);
        }
        bank
    }

    pub fn insert(&mut self, instrument: Box<Instrument>) {
        let id = instrument.id;
        debug_assert!(self.get(id).is_none());
        self.indices[usize::from(id)] = self.entries.len() as u8;
        self.entries.push(instrument);
    }

    pub fn get(&self, id: u8) -> Option<&Instrument> {
        let index = usize::from(self.indices[usize::from(id)]);
        self.entries
            .get(index)
            .filter(|entry| entry.id == id)
            .map(Box::as_ref)
    }

    pub fn get_mut(&mut self, id: u8) -> Option<&mut Instrument> {
        let index = usize::from(self.indices[usize::from(id)]);
        self.entries
            .get_mut(index)
            .filter(|entry| entry.id == id)
            .map(Box::as_mut)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Instrument> {
        self.entries.iter().map(Box::as_ref)
    }

    pub fn keyboards(&mut self) -> impl Iterator<Item = &mut Instrument> {
        let count = if self.live { self.entries.len() } else { 0 };
        self.entries[..count].iter_mut().map(Box::as_mut)
    }

    pub fn synths(&mut self) -> impl Iterator<Item = &mut Synth> {
        self.keyboards()
            .filter_map(|node| node.keyboard.as_deref_mut())
    }
}
