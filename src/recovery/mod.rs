//! Recovery orchestration
//!
//! Main recovery logic, pass management, and state persistence.

mod orchestrator;
mod pass;
mod consistency;
mod state;
mod init;
mod run;
mod status;
mod verify;
mod multipass;
mod variants;
mod throttle;
mod sector_read;
mod chunk_selection;
mod chunk_processor;

#[cfg(test)]
mod sector_position_tests;

pub use orchestrator::*;
pub use pass::*;
pub use consistency::*;
pub use state::*;
pub use init::*;
pub use run::*;
pub use status::*;
pub use verify::*;
pub use multipass::*;
pub use variants::*;
pub use throttle::*;
pub use sector_read::*;
pub use chunk_selection::*;
pub use chunk_processor::*;
