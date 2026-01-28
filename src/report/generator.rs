//! HTML report generator

use anyhow::Result;
use std::path::Path;

use crate::recovery::RecoveryStats;

/// Generate HTML report
pub fn generate_report(
    _output_path: &Path,
    _stats: &RecoveryStats,
    _include_timeline: bool,
) -> Result<()> {
    // TODO: Implement HTML report generation
    todo!("HTML report generation not yet implemented")
}
