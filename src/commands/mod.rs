//! Command handlers
//!
//! Each subcommand has its own module with a `run` function.

mod concat;
mod finalize;
mod info;
mod init;
mod mount;
mod partitions;
mod report;
mod run;
mod status;
mod stream;
mod verify;

use anyhow::Result;
use crate::cli::Commands;

/// Execute a command
pub async fn execute(command: Commands) -> Result<()> {
    match command {
        Commands::Init {
            device,
            output,
            sector_size,
            sectors_per_chunk,
            start_sector,
            end_sector,
            partition,
            read_mode,
            usb_hub,
            usb_port,
            no_power_control,
        } => init::run(
            device,
            output,
            sector_size,
            sectors_per_chunk,
            start_sector,
            end_sector,
            partition,
            read_mode,
            usb_hub,
            usb_port,
            no_power_control,
        ),

        Commands::Run {
            directory,
            pass,
            chunk,
            from_chunk,
            to_chunk,
            reverse,
            dry_run,
            no_power_cycle,
            continue_on_error,
            fill_byte,
            read_mode,
            map,
        } => run::execute(
            directory,
            pass,
            chunk,
            from_chunk,
            to_chunk,
            reverse,
            dry_run,
            no_power_cycle,
            continue_on_error,
            fill_byte,
            read_mode,
            map,
        ),

        Commands::Status { directory, json, chunks, map } => {
            status::run(directory, json, chunks, map)
        }

        Commands::Verify { directory, chunk, fix } => {
            verify::run(directory, chunk, fix)
        }

        Commands::Finalize {
            directory,
            output,
            fill_byte,
            sparse,
            verify,
            force,
        } => finalize::run(directory, output, fill_byte, sparse, verify, force),

        Commands::Report {
            directory,
            output,
            format,
            include_timeline,
        } => report::run(directory, output, format, include_timeline),

        Commands::Info { directory, device } => {
            info::run(directory, device)
        }

        Commands::Partitions {
            directory,
            device,
            timeout,
            attempts,
        } => partitions::run(directory, device, timeout, attempts),

        Commands::Concat {
            directory,
            output,
            fill_byte,
            fill_pattern,
            strict,
            no_progress,
            force,
            fill_gaps,
            region,
        } => concat::run(
            directory,
            output,
            fill_byte,
            fill_pattern,
            strict,
            no_progress,
            force,
            fill_gaps,
            region,
        ),

        Commands::Stream {
            directory,
            fill_byte,
            fill_pattern,
            strict,
            progress,
            buffer_size,
            force,
        } => stream::run(
            directory,
            fill_byte,
            fill_pattern,
            strict,
            progress,
            buffer_size,
            force,
        ),

        Commands::Mount {
            directory,
            mountpoint,
            fill_byte,
            fill_pattern,
            filename,
            foreground,
            cache_size_mb,
        } => mount::run(
            directory,
            mountpoint,
            fill_byte,
            fill_pattern,
            filename,
            foreground,
            cache_size_mb,
        ),
    }
}
