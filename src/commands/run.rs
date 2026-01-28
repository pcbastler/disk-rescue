//! Run command - start or resume recovery

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::{load_session, get_fill_byte, get_read_mode};
use crate::recovery::{self, RunOptions, run_recovery, print_run_summary};

pub fn execute(
    directory: Option<PathBuf>,
    pass: Option<u8>,
    chunk: Option<u32>,
    from_chunk: Option<u32>,
    to_chunk: Option<u32>,
    reverse: bool,
    dry_run: bool,
    no_power_cycle: bool,
    _continue_on_error: bool,
    fill_byte: Option<String>,
    read_mode: Option<String>,
    show_map: bool,
) -> Result<()> {
    let session = load_session(directory)?;

    info!("Starting recovery in {:?}", session.output_dir);

    // Get settings from CLI or config
    let fill_byte_value = get_fill_byte(fill_byte.as_deref(), Some(&session))?;
    let read_mode_value = get_read_mode(read_mode.as_deref(), Some(&session));

    // Get timing and recovery config from session config or use defaults
    let timing_config = session.config.as_ref()
        .map(|c| c.timing.clone())
        .unwrap_or_default();
    let recovery_config = session.config.as_ref()
        .map(|c| c.recovery.clone())
        .unwrap_or_default();

    // Get power config (can be disabled via CLI flag)
    let power_config = if no_power_cycle {
        None
    } else {
        session.config.as_ref().map(|c| c.power.clone())
    };

    let options = RunOptions {
        output_dir: session.output_dir,
        pass,
        pass_config: None, // Use passes from config or defaults
        chunk,
        from_chunk,
        to_chunk,
        reverse,
        dry_run,
        read_mode: read_mode_value,
        skip_complete: true, // Always resume by default
        merge_strategy: recovery::MergeStrategy::KeepBest,
        fill_byte: fill_byte_value,
        timing: timing_config,
        recovery_config,
        power_config,
        show_map,
    };

    let result = run_recovery(options)?;
    print_run_summary(&result);

    Ok(())
}
