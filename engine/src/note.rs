use crate::envelope::Adsr;

#[derive(Clone)]
pub struct Note {
    pub frequency: f64,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub amplitude: f64,
    pub velocity: crate::looper::Velocity,
    pub env: Adsr,
}
