//! The session role is separate from the figurine's character and controls.

pub(crate) enum Role {
    Conductor { song: String },
    Bandmate { schedule: protocol::Schedule },
}
