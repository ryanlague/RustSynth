use crate::presets::InstrumentKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Instrument {
    pub id: u8,
    pub name: String,
    pub kind: InstrumentKind,
}
impl Instrument {
    pub fn label(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() {
            self.kind.preset().name
        } else {
            name
        }
    }
}
