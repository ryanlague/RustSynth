//! The session role is separate from the figurine's character and controls.
use crate::conductor::HandoffPolicy;

pub(crate) enum Role {
    Conductor {
        song: String,
        handoff_policy: HandoffPolicy,
    },
    Bandmate,
}
