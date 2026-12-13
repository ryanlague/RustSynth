//! Track allocation and plain-text assignment summaries.
mod allocation;
mod assignment_table;

pub use allocation::{Assignment, AssignmentTrack};
pub use assignment_table::format_table;

#[cfg(test)]
mod arrangements;
