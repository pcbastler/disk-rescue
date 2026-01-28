//! Forensic logger

use anyhow::Result;
use std::path::Path;

use super::ForensicEvent;

/// Forensic event logger
pub struct ForensicLogger {
    writer: super::LogWriter,
}

impl ForensicLogger {
    /// Create a new forensic logger
    pub fn new(path: &Path) -> Result<Self> {
        Ok(Self {
            writer: super::LogWriter::new(path)?,
        })
    }

    /// Log an event
    pub fn log(&mut self, event: ForensicEvent) -> Result<()> {
        let json = serde_json::to_string(&event)?;
        self.writer.write_line(&json)
    }

    /// Flush pending writes
    pub fn flush(&mut self) -> Result<()> {
        self.writer.flush()
    }
}
