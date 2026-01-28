//! # Disk Rescue
//!
//! Sector-based data recovery tool for failing storage devices.
//!
//! This library provides the core functionality for recovering data from
//! storage devices with failing controllers, using USB power-cycling to
//! handle devices that hang or crash during read operations.

pub mod config;
pub mod device;
pub mod power;
pub mod chunk;
pub mod recovery;
pub mod logging;
pub mod report;
pub mod progress;
pub mod util;

pub use config::Config;
pub use recovery::Orchestrator;
