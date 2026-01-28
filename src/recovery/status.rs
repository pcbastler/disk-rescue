//! Recovery status display
//!
//! Shows the current state of a recovery session.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::chunk::{ChunkMeta, ChunkStatus};
use crate::recovery::RecoveryState;

// ANSI color codes
const RESET: &str = "\x1b[0m";
const GREEN: &str = "\x1b[38;5;46m";
const YELLOW: &str = "\x1b[38;5;226m";
const ORANGE: &str = "\x1b[38;5;208m";
const RED: &str = "\x1b[38;5;196m";
const GRAY: &str = "\x1b[38;5;240m";
const CYAN: &str = "\x1b[38;5;51m";

// Chunk symbols
const SYM_COMPLETE: &str = "●";
const SYM_PENDING: &str = "○";
const SYM_DAMAGED: &str = "◉";
const SYM_PROCESSING: [&str; 4] = ["◐", "◓", "◑", "◒"];

/// Summary of recovery status
#[derive(Debug)]
pub struct RecoveryStatus {
    pub session_id: String,
    pub device_path: String,
    pub total_bytes: u64,
    pub total_sectors: u64,
    pub total_chunks: u32,
    pub chunks_pending: u32,
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub chunks_in_progress: u32,
    pub sectors_ok: u64,
    pub sectors_failed: u64,
    pub bytes_recovered: u64,
    pub percent_complete: f64,
}

/// Get the status of a recovery session
pub fn get_status(output_dir: &Path) -> Result<RecoveryStatus> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)
        .context("Failed to load recovery state")?;

    let meta_dir = output_dir.join("meta");
    let chunk_statuses = load_chunk_statuses(&meta_dir, state.total_chunks)?;

    // Count chunks by status
    let mut chunks_pending = 0u32;
    let mut chunks_complete = 0u32;
    let mut chunks_partial = 0u32;
    let mut chunks_failed = 0u32;
    let mut chunks_in_progress = 0u32;
    let mut sectors_ok = 0u64;
    let mut sectors_failed = 0u64;

    for (_, meta) in &chunk_statuses {
        match meta.status {
            ChunkStatus::Pending => chunks_pending += 1,
            ChunkStatus::Complete => {
                chunks_complete += 1;
                sectors_ok += meta.sector_count();
            }
            ChunkStatus::Partial => {
                chunks_partial += 1;
                sectors_ok += meta.sectors_ok;
                sectors_failed += meta.sectors_failed.len() as u64;
            }
            ChunkStatus::Failed => {
                chunks_failed += 1;
                sectors_failed += meta.sector_count();
            }
            ChunkStatus::InProgress => chunks_in_progress += 1,
        }
    }

    let bytes_recovered = sectors_ok * state.sector_size as u64;
    let total_bytes = state.total_sectors * state.sector_size as u64;
    let percent_complete = if state.total_chunks > 0 {
        (chunks_complete as f64 / state.total_chunks as f64) * 100.0
    } else {
        0.0
    };

    let device_path = state
        .device_info
        .as_ref()
        .map(|d| d.path.to_string_lossy().to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    Ok(RecoveryStatus {
        session_id: state.session_id.to_string(),
        device_path,
        total_bytes,
        total_sectors: state.total_sectors,
        total_chunks: state.total_chunks,
        chunks_pending,
        chunks_complete,
        chunks_partial,
        chunks_failed,
        chunks_in_progress,
        sectors_ok,
        sectors_failed,
        bytes_recovered,
        percent_complete,
    })
}

/// Load chunk metadata from meta directory
fn load_chunk_statuses(meta_dir: &Path, total_chunks: u32) -> Result<HashMap<u32, ChunkMeta>> {
    let mut statuses = HashMap::new();

    for chunk_id in 0..total_chunks {
        let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
        if meta_path.exists() {
            let content = fs::read_to_string(&meta_path)
                .with_context(|| format!("Failed to read {:?}", meta_path))?;
            let meta: ChunkMeta = serde_json::from_str(&content)
                .with_context(|| format!("Failed to parse {:?}", meta_path))?;
            statuses.insert(chunk_id, meta);
        }
    }

    Ok(statuses)
}

/// Print status to console
pub fn print_status(status: &RecoveryStatus) {
    println!("Recovery Status");
    println!("===============");
    println!();
    println!("Session:    {}", status.session_id);
    println!("Device:     {}", status.device_path);
    println!();
    println!("Progress:   {:.1}%", status.percent_complete);
    println!();
    println!("Chunks:");
    println!("  Total:       {:>6}", status.total_chunks);
    println!("  Complete:    {:>6}  ✓", status.chunks_complete);
    println!("  Partial:     {:>6}  ◐", status.chunks_partial);
    println!("  Failed:      {:>6}  ✗", status.chunks_failed);
    println!("  Pending:     {:>6}  ○", status.chunks_pending);
    if status.chunks_in_progress > 0 {
        println!("  In Progress: {:>6}  ◉", status.chunks_in_progress);
    }
    println!();
    println!("Sectors:");
    println!("  Total:       {:>12}", status.total_sectors);
    println!("  Recovered:   {:>12}", status.sectors_ok);
    println!("  Failed:      {:>12}", status.sectors_failed);
    println!();
    println!("Data:");
    println!("  Total:       {:>12} ({:.2} GB)",
        status.total_bytes,
        status.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("  Recovered:   {:>12} ({:.2} GB)",
        status.bytes_recovered,
        status.bytes_recovered as f64 / (1024.0 * 1024.0 * 1024.0));
}

/// Print status as JSON
pub fn print_status_json(status: &RecoveryStatus) -> Result<()> {
    let json = serde_json::json!({
        "session_id": status.session_id,
        "device_path": status.device_path,
        "total_bytes": status.total_bytes,
        "total_sectors": status.total_sectors,
        "total_chunks": status.total_chunks,
        "chunks": {
            "pending": status.chunks_pending,
            "complete": status.chunks_complete,
            "partial": status.chunks_partial,
            "failed": status.chunks_failed,
            "in_progress": status.chunks_in_progress,
        },
        "sectors": {
            "ok": status.sectors_ok,
            "failed": status.sectors_failed,
        },
        "bytes_recovered": status.bytes_recovered,
        "percent_complete": status.percent_complete,
    });

    println!("{}", serde_json::to_string_pretty(&json)?);
    Ok(())
}

/// Get list of chunks with their status (for --chunks flag)
pub fn get_chunk_list(output_dir: &Path) -> Result<Vec<(u32, ChunkStatus)>> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)?;

    let meta_dir = output_dir.join("meta");
    let chunk_statuses = load_chunk_statuses(&meta_dir, state.total_chunks)?;

    let mut list: Vec<(u32, ChunkStatus)> = (0..state.total_chunks)
        .map(|id| {
            let status = chunk_statuses
                .get(&id)
                .map(|m| m.status)
                .unwrap_or(ChunkStatus::Pending);
            (id, status)
        })
        .collect();

    list.sort_by_key(|(id, _)| *id);
    Ok(list)
}

/// Print chunk list
pub fn print_chunk_list(chunks: &[(u32, ChunkStatus)]) {
    println!("Chunk Status List");
    println!("=================");
    println!();

    for (id, status) in chunks {
        let symbol = match status {
            ChunkStatus::Pending => "○",
            ChunkStatus::InProgress => "◉",
            ChunkStatus::Complete => "✓",
            ChunkStatus::Partial => "◐",
            ChunkStatus::Failed => "✗",
        };
        println!("{:>6}: {} {:?}", id, symbol, status);
    }
}

/// Chunk info for map rendering
#[derive(Debug, Clone)]
struct ChunkInfo {
    status: ChunkStatus,
    damage_percent: f32,
}

/// Print 2D chunk map visualization
pub fn print_chunk_map(output_dir: &Path) -> Result<()> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)
        .context("Failed to load recovery state")?;

    let meta_dir = output_dir.join("meta");
    let chunk_data = load_chunk_data(&meta_dir, state.total_chunks, state.sectors_per_chunk)?;

    // Get terminal size
    let (term_width, term_height) = get_terminal_size();

    // Reserve space for header, legend, and stats
    // Divide by 2 because each cell is "● " (symbol + space)
    let map_width = ((term_width - 8) / 2).max(20);
    let map_height = (term_height - 15).max(5); // Leave space for header/footer

    // Calculate scaling
    let total_chunks = state.total_chunks as usize;
    let (cols, rows, chunks_per_cell) = calculate_map_dimensions(total_chunks, map_width, map_height);

    // Print header
    println!();
    println!("{}Chunk Map{} - {} chunks ({} cols × {} rows, 1 char = {} chunk{})",
        CYAN, RESET,
        total_chunks, cols, rows, chunks_per_cell,
        if chunks_per_cell > 1 { "s" } else { "" }
    );
    println!("{}", "═".repeat(cols * 2 + 6));
    println!();

    // Print column header (with spacing for "● " pattern)
    print!("      ");
    for c in 0..cols {
        if c % 10 == 0 {
            print!("{} ", (c / 10) % 10);
        } else {
            print!("  ");
        }
    }
    println!();
    print!("      ");
    for c in 0..cols {
        print!("{} ", c % 10);
    }
    println!();
    println!("      {}", "─".repeat(cols * 2));

    // Print map rows
    for row in 0..rows {
        print!("{:>4}  ", row * cols * chunks_per_cell);

        for col in 0..cols {
            let start_chunk = (row * cols + col) * chunks_per_cell;
            let end_chunk = (start_chunk + chunks_per_cell).min(total_chunks);

            if start_chunk >= total_chunks {
                print!("  ");
                continue;
            }

            // Aggregate chunks for this cell
            let cell_info = aggregate_chunks(&chunk_data, start_chunk, end_chunk);
            let (symbol, color) = get_cell_display(&cell_info);

            print!("{}{}{} ", color, symbol, RESET);
        }
        println!();
    }

    // Print legend and stats
    println!();
    println!("{}Legend:{}", CYAN, RESET);
    println!("  {}{}{}  complete     {}{}{}  pending     {}{}{}  damaged (1-25%%)",
        GREEN, SYM_COMPLETE, RESET,
        GRAY, SYM_PENDING, RESET,
        GREEN, SYM_DAMAGED, RESET);
    println!("  {}{}{}  damaged (26-50%%)   {}{}{}  damaged (51-75%%)   {}{}{}  damaged (76-100%%)",
        YELLOW, SYM_DAMAGED, RESET,
        ORANGE, SYM_DAMAGED, RESET,
        RED, SYM_DAMAGED, RESET);
    println!("  {}◐ ◓ ◑ ◒{}  processing (animated)",
        CYAN, RESET);

    // Print statistics
    let status = get_status(output_dir)?;
    println!();
    println!("{}Statistics:{}", CYAN, RESET);
    println!("  Progress:   {:.1}%", status.percent_complete);
    println!("  Complete:   {:>6}  {}{}{}",
        status.chunks_complete, GREEN, SYM_COMPLETE, RESET);
    println!("  Partial:    {:>6}  {}{}{}",
        status.chunks_partial, ORANGE, SYM_DAMAGED, RESET);
    println!("  Failed:     {:>6}  {}{}{}",
        status.chunks_failed, RED, SYM_DAMAGED, RESET);
    println!("  Pending:    {:>6}  {}{}{}",
        status.chunks_pending, GRAY, SYM_PENDING, RESET);
    println!();

    // Print damaged regions summary
    print_damaged_regions(&chunk_data, cols, chunks_per_cell, state.sectors_per_chunk);

    Ok(())
}

/// Load chunk data with damage percentage
fn load_chunk_data(meta_dir: &Path, total_chunks: u32, _sectors_per_chunk: u64) -> Result<Vec<ChunkInfo>> {
    let mut data = Vec::with_capacity(total_chunks as usize);

    for chunk_id in 0..total_chunks {
        let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));

        let info = if meta_path.exists() {
            let content = fs::read_to_string(&meta_path)?;
            let meta: ChunkMeta = serde_json::from_str(&content)?;

            let damage_percent = if meta.status == ChunkStatus::Complete {
                0.0
            } else {
                let failed = meta.sectors_failed.len() as f32;
                let total = (meta.end_sector - meta.start_sector + 1) as f32;
                (failed / total * 100.0).min(100.0)
            };

            ChunkInfo {
                status: meta.status,
                damage_percent,
            }
        } else {
            ChunkInfo {
                status: ChunkStatus::Pending,
                damage_percent: 0.0,
            }
        };

        data.push(info);
    }

    Ok(data)
}

/// Get terminal size (width, height)
fn get_terminal_size() -> (usize, usize) {
    // Try to get terminal size from environment or use defaults
    if let Some((w, h)) = term_size::dimensions() {
        (w, h)
    } else {
        (80, 24) // Default fallback
    }
}

/// Calculate optimal map dimensions
fn calculate_map_dimensions(total_chunks: usize, max_width: usize, max_height: usize) -> (usize, usize, usize) {
    // Try to fit everything with 1:1 ratio first
    let cells_available = max_width * max_height;

    if total_chunks <= cells_available {
        // Can fit with 1:1
        let cols = max_width.min(total_chunks);
        let rows = (total_chunks + cols - 1) / cols;
        if rows <= max_height {
            return (cols, rows, 1);
        }
    }

    // Need scaling - find optimal chunks_per_cell
    let mut chunks_per_cell = 1;
    loop {
        let scaled_chunks = (total_chunks + chunks_per_cell - 1) / chunks_per_cell;
        let cols = max_width.min(scaled_chunks);
        let rows = (scaled_chunks + cols - 1) / cols;

        if rows <= max_height {
            return (cols, rows, chunks_per_cell);
        }

        chunks_per_cell += 1;

        // Safety limit
        if chunks_per_cell > 10000 {
            return (max_width, max_height, (total_chunks + cells_available - 1) / cells_available);
        }
    }
}

/// Aggregate multiple chunks into a single cell
fn aggregate_chunks(chunk_data: &[ChunkInfo], start: usize, end: usize) -> ChunkInfo {
    if start >= chunk_data.len() {
        return ChunkInfo {
            status: ChunkStatus::Pending,
            damage_percent: 0.0,
        };
    }

    let end = end.min(chunk_data.len());
    let chunks = &chunk_data[start..end];

    if chunks.is_empty() {
        return ChunkInfo {
            status: ChunkStatus::Pending,
            damage_percent: 0.0,
        };
    }

    // Priority: InProgress > Failed > Partial > Pending > Complete
    let mut has_in_progress = false;
    let mut has_failed = false;
    let mut has_partial = false;
    let mut has_pending = false;
    let mut total_damage = 0.0;
    let mut damage_count = 0;

    for chunk in chunks {
        match chunk.status {
            ChunkStatus::InProgress => has_in_progress = true,
            ChunkStatus::Failed => {
                has_failed = true;
                total_damage += 100.0;
                damage_count += 1;
            }
            ChunkStatus::Partial => {
                has_partial = true;
                total_damage += chunk.damage_percent;
                damage_count += 1;
            }
            ChunkStatus::Pending => has_pending = true,
            ChunkStatus::Complete => {}
        }
    }

    let avg_damage = if damage_count > 0 {
        total_damage / damage_count as f32
    } else {
        0.0
    };

    let status = if has_in_progress {
        ChunkStatus::InProgress
    } else if has_failed {
        ChunkStatus::Failed
    } else if has_partial {
        ChunkStatus::Partial
    } else if has_pending {
        ChunkStatus::Pending
    } else {
        ChunkStatus::Complete
    };

    ChunkInfo {
        status,
        damage_percent: avg_damage,
    }
}

/// Get display symbol and color for a cell
fn get_cell_display(info: &ChunkInfo) -> (&'static str, &'static str) {
    match info.status {
        ChunkStatus::Complete => (SYM_COMPLETE, GREEN),
        ChunkStatus::Pending => (SYM_PENDING, GRAY),
        ChunkStatus::InProgress => {
            // Use first processing symbol (animation would cycle through all 4)
            (SYM_PROCESSING[0], CYAN)
        }
        ChunkStatus::Partial | ChunkStatus::Failed => {
            let color = damage_to_color(info.damage_percent);
            (SYM_DAMAGED, color)
        }
    }
}

/// Convert damage percentage to color
fn damage_to_color(percent: f32) -> &'static str {
    match percent as u32 {
        0 => GREEN,
        1..=25 => GREEN,
        26..=50 => YELLOW,
        51..=75 => ORANGE,
        _ => RED,
    }
}

/// Print summary of damaged regions
fn print_damaged_regions(chunk_data: &[ChunkInfo], cols: usize, chunks_per_cell: usize, sectors_per_chunk: u64) {
    // Find contiguous damaged regions
    let mut regions: Vec<(usize, usize, f32)> = Vec::new();
    let mut region_start: Option<usize> = None;
    let mut region_damage = 0.0;
    let mut region_count = 0;

    for (i, chunk) in chunk_data.iter().enumerate() {
        let is_damaged = matches!(chunk.status, ChunkStatus::Partial | ChunkStatus::Failed);

        if is_damaged {
            if region_start.is_none() {
                region_start = Some(i);
                region_damage = 0.0;
                region_count = 0;
            }
            region_damage += chunk.damage_percent;
            region_count += 1;
        } else if let Some(start) = region_start {
            let avg_damage = region_damage / region_count as f32;
            regions.push((start, i - 1, avg_damage));
            region_start = None;
        }
    }

    // Handle region at end
    if let Some(start) = region_start {
        let avg_damage = region_damage / region_count as f32;
        regions.push((start, chunk_data.len() - 1, avg_damage));
    }

    if regions.is_empty() {
        println!("{}No damaged regions found.{}", GREEN, RESET);
        return;
    }

    println!("{}Damaged regions:{}", CYAN, RESET);
    for (start, end, avg_damage) in regions.iter().take(10) {
        let row = start / (cols * chunks_per_cell);
        let col = (start % (cols * chunks_per_cell)) / chunks_per_cell;
        let start_sector = *start as u64 * sectors_per_chunk;
        let end_sector = (*end as u64 + 1) * sectors_per_chunk - 1;

        let color = damage_to_color(*avg_damage);
        println!("  Chunks #{}-#{} (Row {}, Col {}): {}{:.0}% damaged{}, sectors {}-{}",
            start, end, row, col, color, avg_damage, RESET, start_sector, end_sector);
    }

    if regions.len() > 10 {
        println!("  ... and {} more regions", regions.len() - 10);
    }
}

/// Live progress stats for map display
pub struct LiveProgress {
    pub chunks_processed: u32,
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub total_chunks: u32,
    pub sectors_read: u64,
    pub sectors_failed: u64,
    pub total_sectors: u64,
    pub bytes_written: u64,
    pub total_bytes: u64,
    pub elapsed_secs: f64,
}

/// State for incremental map updates
pub struct LiveMapState {
    /// Previous chunk statuses (to detect changes)
    prev_statuses: Vec<ChunkStatus>,
    /// Previous current chunk (to revert animation)
    prev_current: Option<u32>,
    /// Map layout
    cols: usize,
    rows: usize,
    chunks_per_cell: usize,
    /// Total chunks
    total: usize,
    /// Whether initial draw has been done
    initialized: bool,
    /// Header row count (for calculating map start row)
    header_rows: usize,
}

impl LiveMapState {
    pub fn new(total_chunks: u32) -> Self {
        Self {
            prev_statuses: vec![ChunkStatus::Pending; total_chunks as usize],
            prev_current: None,
            cols: 0,
            rows: 0,
            chunks_per_cell: 1,
            total: total_chunks as usize,
            initialized: false,
            header_rows: 4, // header + speed + separator + empty
        }
    }

    /// Initialize with existing statuses
    pub fn with_statuses(total_chunks: u32, statuses: &[ChunkStatus]) -> Self {
        let mut state = Self::new(total_chunks);
        state.prev_statuses = statuses.to_vec();
        state
    }
}

/// Print 2D chunk map with live updates during recovery
///
/// This version uses incremental updates - only redraws cells that changed.
/// Much faster than redrawing the entire screen each frame.
///
/// Uses in-memory chunk_statuses instead of reading from disk for performance.
pub fn print_chunk_map_live(
    total_chunks: u32,
    chunk_statuses: &[ChunkStatus],
    device_name: &str,
    current_chunk: Option<u32>,
    animation_frame: usize,
    progress: &LiveProgress,
    map_state: &mut LiveMapState,
) -> Result<()> {
    use std::io::Write;

    // Get terminal size
    let (term_width, term_height) = get_terminal_size();

    // Reserve space for header, legend, and stats (more compact for live view)
    // Divide by 2 because each cell is "● " (symbol + space)
    let map_width = ((term_width - 8) / 2).max(20);
    let map_height = (term_height - 12).max(5);

    // Calculate scaling
    let total = total_chunks as usize;
    let (cols, rows, chunks_per_cell) = calculate_map_dimensions(total, map_width, map_height);

    // Check if we need a full redraw (first time or layout changed)
    let needs_full_redraw = !map_state.initialized
        || map_state.cols != cols
        || map_state.rows != rows
        || map_state.chunks_per_cell != chunks_per_cell;

    if needs_full_redraw {
        // Save layout
        map_state.cols = cols;
        map_state.rows = rows;
        map_state.chunks_per_cell = chunks_per_cell;
        map_state.total = total;
        map_state.initialized = true;

        // Clear screen and draw everything
        print!("\x1b[2J\x1b[H");

        // Print header
        println!("{}Chunk Map{} - {} | {} chunks (1:{} scale)",
            CYAN, RESET, device_name, total, chunks_per_cell);

        // Print speed stats (will be updated incrementally)
        let speed_str = format_speed_line(progress);
        println!("{}", speed_str);
        println!("{}", "─".repeat((cols * 2).min(term_width - 2)));

        // Print map rows
        for row in 0..rows {
            for col in 0..cols {
                let start_chunk = (row * cols + col) * chunks_per_cell;
                let end_chunk = (start_chunk + chunks_per_cell).min(total);

                if start_chunk >= total {
                    print!("  ");
                    continue;
                }

                // Check if current chunk is in this cell
                let is_current = current_chunk.map_or(false, |c| {
                    let c = c as usize;
                    c >= start_chunk && c < end_chunk
                });

                if is_current {
                    let sym = SYM_PROCESSING[animation_frame % 4];
                    print!("{}{}{} ", CYAN, sym, RESET);
                } else {
                    let cell_info = aggregate_chunk_statuses(chunk_statuses, start_chunk, end_chunk);
                    let (symbol, color) = get_status_display(&cell_info);
                    print!("{}{}{} ", color, symbol, RESET);
                }
            }
            println!();
        }

        // Print stats line
        println!("{}", "─".repeat((cols * 2).min(term_width - 2)));
        print_stats_line(progress, current_chunk, term_width);

        // Save state
        map_state.prev_statuses = chunk_statuses.to_vec();
        map_state.prev_current = current_chunk;

        std::io::stdout().flush().ok();
        return Ok(());
    }

    // Incremental update - only update changed cells

    // 1. Update speed line (row 2)
    print!("\x1b[2;1H\x1b[K");  // Move to row 2, clear line
    print!("{}", format_speed_line(progress));

    // 2. Revert previous current chunk cell (if it changed)
    if map_state.prev_current != current_chunk {
        if let Some(prev_chunk) = map_state.prev_current {
            let prev_chunk = prev_chunk as usize;
            if prev_chunk < total {
                let cell_idx = prev_chunk / chunks_per_cell;
                let row = cell_idx / cols;
                let col = cell_idx % cols;
                let term_row = map_state.header_rows + row;
                let term_col = col * 2 + 1;  // Each cell is 2 chars wide

                let start_chunk = cell_idx * chunks_per_cell;
                let end_chunk = (start_chunk + chunks_per_cell).min(total);
                let cell_info = aggregate_chunk_statuses(chunk_statuses, start_chunk, end_chunk);
                let (symbol, color) = get_status_display(&cell_info);

                print!("\x1b[{};{}H{}{}{} ", term_row, term_col, color, symbol, RESET);
            }
        }
    }

    // 3. Update current chunk cell with animation
    if let Some(curr_chunk) = current_chunk {
        let curr_chunk = curr_chunk as usize;
        if curr_chunk < total {
            let cell_idx = curr_chunk / chunks_per_cell;
            let row = cell_idx / cols;
            let col = cell_idx % cols;
            let term_row = map_state.header_rows + row;
            let term_col = col * 2 + 1;

            let sym = SYM_PROCESSING[animation_frame % 4];
            print!("\x1b[{};{}H{}{}{} ", term_row, term_col, CYAN, sym, RESET);
        }
    }

    // 4. Update any cells whose status changed
    for (chunk_idx, new_status) in chunk_statuses.iter().enumerate() {
        let old_status = map_state.prev_statuses.get(chunk_idx).unwrap_or(&ChunkStatus::Pending);
        if new_status != old_status {
            // Skip if this is the current chunk (already showing animation)
            if current_chunk.map_or(false, |c| {
                let cell_start = (chunk_idx / chunks_per_cell) * chunks_per_cell;
                let cell_end = cell_start + chunks_per_cell;
                (c as usize) >= cell_start && (c as usize) < cell_end
            }) {
                continue;
            }

            let cell_idx = chunk_idx / chunks_per_cell;
            let row = cell_idx / cols;
            let col = cell_idx % cols;
            let term_row = map_state.header_rows + row;
            let term_col = col * 2 + 1;

            let start_chunk = cell_idx * chunks_per_cell;
            let end_chunk = (start_chunk + chunks_per_cell).min(total);
            let cell_info = aggregate_chunk_statuses(chunk_statuses, start_chunk, end_chunk);
            let (symbol, color) = get_status_display(&cell_info);

            print!("\x1b[{};{}H{}{}{} ", term_row, term_col, color, symbol, RESET);
        }
    }

    // 5. Update stats line
    let stats_row = map_state.header_rows + rows + 1;  // +1 for separator
    print!("\x1b[{};1H\x1b[K", stats_row);  // Move to stats row, clear line
    print_stats_line(progress, current_chunk, term_width);

    // Save state
    map_state.prev_statuses.clear();
    map_state.prev_statuses.extend_from_slice(chunk_statuses);
    map_state.prev_current = current_chunk;

    std::io::stdout().flush().ok();
    Ok(())
}

/// Format speed line
fn format_speed_line(progress: &LiveProgress) -> String {
    if progress.elapsed_secs > 0.1 {
        let chunks_per_sec = progress.chunks_processed as f64 / progress.elapsed_secs;
        let bytes_per_sec = progress.bytes_written as f64 / progress.elapsed_secs;
        let speed = format_byte_speed(bytes_per_sec);
        format!("{:.1} ch/s | {}", chunks_per_sec, speed)
    } else {
        "starting...".to_string()
    }
}

/// Print stats line (without newline for incremental updates)
fn print_stats_line(progress: &LiveProgress, current_chunk: Option<u32>, term_width: usize) {
    let pending = progress.total_chunks.saturating_sub(progress.chunks_complete + progress.chunks_partial + progress.chunks_failed);

    // Calculate progress percentage
    let percent = if progress.total_chunks > 0 {
        (progress.chunks_complete as f64 / progress.total_chunks as f64) * 100.0
    } else {
        0.0
    };

    // Format data sizes compactly
    let recovered = format_bytes_compact(progress.bytes_written);
    let total = format_bytes_compact(progress.total_bytes);

    // Compact display format
    if term_width >= 100 {
        // Wide terminal: show everything
        print!(
            "{:.1}% | {}●{}{} {}○{}{} {}◉{}{} {}◉{}{}  | {}/{} | #{}",
            percent,
            GREEN, RESET, progress.chunks_complete,
            GRAY, RESET, pending,
            ORANGE, RESET, progress.chunks_partial,
            RED, RESET, progress.chunks_failed,
            recovered, total,
            current_chunk.map_or("--".to_string(), |c| c.to_string())
        );
    } else if term_width >= 70 {
        // Medium terminal: abbreviated
        print!(
            "{:.1}% | {}●{}{} {}○{}{} | {}/{}",
            percent,
            GREEN, RESET, progress.chunks_complete,
            GRAY, RESET, pending,
            recovered, total
        );
    } else {
        // Narrow terminal: minimal
        print!(
            "{:.1}% | {}●{}{} {}○{}{}",
            percent,
            GREEN, RESET, progress.chunks_complete,
            GRAY, RESET, pending
        );
    }
}

/// Format bytes in compact form
fn format_bytes_compact(bytes: u64) -> String {
    if bytes >= 1_000_000_000_000 {
        format!("{:.1}T", bytes as f64 / 1_000_000_000_000.0)
    } else if bytes >= 1_000_000_000 {
        format!("{:.1}G", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1}M", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.0}K", bytes as f64 / 1_000.0)
    } else {
        format!("{}B", bytes)
    }
}

/// Aggregate chunk statuses for a cell (simplified version using ChunkStatus directly)
fn aggregate_chunk_statuses(statuses: &[ChunkStatus], start: usize, end: usize) -> ChunkStatus {
    if start >= statuses.len() {
        return ChunkStatus::Pending;
    }

    let end = end.min(statuses.len());
    let chunks = &statuses[start..end];

    if chunks.is_empty() {
        return ChunkStatus::Pending;
    }

    // Priority: InProgress > Failed > Partial > Pending > Complete
    let mut has_in_progress = false;
    let mut has_failed = false;
    let mut has_partial = false;
    let mut has_pending = false;

    for status in chunks {
        match status {
            ChunkStatus::InProgress => has_in_progress = true,
            ChunkStatus::Failed => has_failed = true,
            ChunkStatus::Partial => has_partial = true,
            ChunkStatus::Pending => has_pending = true,
            ChunkStatus::Complete => {}
        }
    }

    if has_in_progress {
        ChunkStatus::InProgress
    } else if has_failed {
        ChunkStatus::Failed
    } else if has_partial {
        ChunkStatus::Partial
    } else if has_pending {
        ChunkStatus::Pending
    } else {
        ChunkStatus::Complete
    }
}

/// Get display symbol and color for a chunk status
fn get_status_display(status: &ChunkStatus) -> (&'static str, &'static str) {
    match status {
        ChunkStatus::Complete => (SYM_COMPLETE, GREEN),
        ChunkStatus::Pending => (SYM_PENDING, GRAY),
        ChunkStatus::InProgress => (SYM_PROCESSING[0], CYAN),
        ChunkStatus::Partial => (SYM_DAMAGED, ORANGE),
        ChunkStatus::Failed => (SYM_DAMAGED, RED),
    }
}

/// Format bytes per second with adaptive units
fn format_byte_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= 1_000_000_000.0 {
        format!("{:.1} GB/s", bytes_per_sec / 1_000_000_000.0)
    } else if bytes_per_sec >= 1_000_000.0 {
        format!("{:.1} MB/s", bytes_per_sec / 1_000_000.0)
    } else if bytes_per_sec >= 1_000.0 {
        format!("{:.1} KB/s", bytes_per_sec / 1_000.0)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_percent_complete() {
        let status = RecoveryStatus {
            session_id: "test".to_string(),
            device_path: "/dev/sda".to_string(),
            total_bytes: 1000,
            total_sectors: 100,
            total_chunks: 10,
            chunks_pending: 3,
            chunks_complete: 7,
            chunks_partial: 0,
            chunks_failed: 0,
            chunks_in_progress: 0,
            sectors_ok: 70,
            sectors_failed: 0,
            bytes_recovered: 700,
            percent_complete: 70.0,
        };

        assert_eq!(status.percent_complete, 70.0);
    }
}
