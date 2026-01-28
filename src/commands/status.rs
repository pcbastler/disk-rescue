//! Status command - show recovery progress and statistics

use anyhow::Result;
use std::path::PathBuf;

use crate::cli::load_session;
use crate::recovery::{get_status, print_status, print_status_json, get_chunk_list, print_chunk_list, print_chunk_map};

pub fn run(directory: Option<PathBuf>, json: bool, chunks: bool, map: bool) -> Result<()> {
    let session = load_session(directory)?;

    if map {
        print_chunk_map(&session.output_dir)?;
    } else if chunks {
        let chunk_list = get_chunk_list(&session.output_dir)?;
        print_chunk_list(&chunk_list);
    } else {
        let status = get_status(&session.output_dir)?;
        if json {
            print_status_json(&status)?;
        } else {
            print_status(&status);
        }
    }

    Ok(())
}
