//! Configuration management
//!
//! Handles loading, validation, and management of recovery configuration.

mod types;
mod loader;
mod defaults;

pub use types::*;
pub use loader::{load_config, save_config, load_session_config};
pub use defaults::default_config;
