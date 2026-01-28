//! HTML report generator
//!
//! Generates comprehensive HTML reports for recovery sessions.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use crate::chunk::{ChunkMeta, ChunkStatus};
use crate::recovery::RecoveryState;

/// Options for report generation
pub struct ReportOptions {
    /// Include event timeline
    pub include_timeline: bool,
    /// Output format
    pub format: ReportFormat,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            include_timeline: false,
            format: ReportFormat::Html,
        }
    }
}

/// Report output format
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReportFormat {
    Html,
    Json,
    Text,
}

/// Report data structure
#[derive(Debug)]
pub struct ReportData {
    pub session_id: String,
    pub device_path: String,
    pub device_model: Option<String>,
    pub device_serial: Option<String>,
    pub total_bytes: u64,
    pub total_sectors: u64,
    pub sector_size: u32,
    pub total_chunks: u32,
    pub sectors_per_chunk: u64,
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub chunks_pending: u32,
    pub sectors_ok: u64,
    pub sectors_failed: u64,
    pub percent_complete: f64,
    pub generated_at: DateTime<Utc>,
    pub chunk_statuses: Vec<ChunkStatus>,
}

/// Generate report for a recovery session
pub fn generate_report(output_dir: &Path, options: ReportOptions) -> Result<ReportData> {
    // Load state
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)
        .context("Failed to load recovery state")?;

    // Load all chunk metadata
    let meta_dir = output_dir.join("meta");
    let chunk_metas = load_all_chunk_metadata(&meta_dir, state.total_chunks)?;

    // Calculate statistics
    let mut chunks_complete = 0u32;
    let mut chunks_partial = 0u32;
    let mut chunks_failed = 0u32;
    let mut chunks_pending = 0u32;
    let mut sectors_ok = 0u64;
    let mut sectors_failed = 0u64;
    let mut chunk_statuses = Vec::with_capacity(state.total_chunks as usize);

    for chunk_id in 0..state.total_chunks {
        let status = chunk_metas
            .get(&chunk_id)
            .map(|m| m.status)
            .unwrap_or(ChunkStatus::Pending);

        chunk_statuses.push(status);

        match status {
            ChunkStatus::Complete => {
                chunks_complete += 1;
                let start = chunk_id as u64 * state.sectors_per_chunk;
                let end = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
                    .min(state.total_sectors.saturating_sub(1));
                sectors_ok += end - start + 1;
            }
            ChunkStatus::Partial => {
                chunks_partial += 1;
                if let Some(meta) = chunk_metas.get(&chunk_id) {
                    sectors_ok += meta.sectors_ok;
                    sectors_failed += meta.sectors_failed.len() as u64;
                }
            }
            ChunkStatus::Failed => {
                chunks_failed += 1;
                let start = chunk_id as u64 * state.sectors_per_chunk;
                let end = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
                    .min(state.total_sectors.saturating_sub(1));
                sectors_failed += end - start + 1;
            }
            ChunkStatus::Pending | ChunkStatus::InProgress => {
                chunks_pending += 1;
            }
        }
    }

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

    let device_model = state.device_info.as_ref().and_then(|d| d.model.clone());
    let device_serial = state.device_info.as_ref().and_then(|d| d.serial.clone());
    let total_bytes = state.device_info.as_ref().map(|d| d.total_bytes).unwrap_or(0);

    Ok(ReportData {
        session_id: state.session_id.to_string(),
        device_path,
        device_model,
        device_serial,
        total_bytes,
        total_sectors: state.total_sectors,
        sector_size: state.sector_size,
        total_chunks: state.total_chunks,
        sectors_per_chunk: state.sectors_per_chunk,
        chunks_complete,
        chunks_partial,
        chunks_failed,
        chunks_pending,
        sectors_ok,
        sectors_failed,
        percent_complete,
        generated_at: Utc::now(),
        chunk_statuses,
    })
}

/// Load all chunk metadata
fn load_all_chunk_metadata(meta_dir: &Path, total_chunks: u32) -> Result<HashMap<u32, ChunkMeta>> {
    let mut metas = HashMap::new();

    for chunk_id in 0..total_chunks {
        let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
        if meta_path.exists() {
            let content = fs::read_to_string(&meta_path)?;
            let meta: ChunkMeta = serde_json::from_str(&content)?;
            metas.insert(chunk_id, meta);
        }
    }

    Ok(metas)
}

/// Write HTML report to file
pub fn write_html_report(report: &ReportData, output_path: &Path) -> Result<()> {
    let html = generate_html(report);
    let mut file = File::create(output_path)?;
    file.write_all(html.as_bytes())?;
    Ok(())
}

/// Write JSON report to file
pub fn write_json_report(report: &ReportData, output_path: &Path) -> Result<()> {
    let json = serde_json::json!({
        "session_id": report.session_id,
        "device": {
            "path": report.device_path,
            "model": report.device_model,
            "serial": report.device_serial,
            "total_bytes": report.total_bytes,
            "total_sectors": report.total_sectors,
            "sector_size": report.sector_size,
        },
        "chunks": {
            "total": report.total_chunks,
            "sectors_per_chunk": report.sectors_per_chunk,
            "complete": report.chunks_complete,
            "partial": report.chunks_partial,
            "failed": report.chunks_failed,
            "pending": report.chunks_pending,
        },
        "sectors": {
            "total": report.total_sectors,
            "ok": report.sectors_ok,
            "failed": report.sectors_failed,
        },
        "percent_complete": report.percent_complete,
        "generated_at": report.generated_at.to_rfc3339(),
    });

    let content = serde_json::to_string_pretty(&json)?;
    fs::write(output_path, content)?;
    Ok(())
}

/// Write text report to file
pub fn write_text_report(report: &ReportData, output_path: &Path) -> Result<()> {
    let text = generate_text(report);
    fs::write(output_path, text)?;
    Ok(())
}

/// Generate HTML content
fn generate_html(report: &ReportData) -> String {
    let heatmap_svg = generate_chunk_heatmap(&report.chunk_statuses);

    format!(r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>Disk Rescue Report - {session_id}</title>
    <style>
        * {{ box-sizing: border-box; margin: 0; padding: 0; }}
        body {{
            font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
            background: #1a1a2e;
            color: #eee;
            line-height: 1.6;
            padding: 20px;
        }}
        .container {{ max-width: 1200px; margin: 0 auto; }}
        h1 {{ color: #4fc3f7; margin-bottom: 10px; }}
        h2 {{ color: #81d4fa; margin: 30px 0 15px; border-bottom: 1px solid #333; padding-bottom: 5px; }}
        .header {{ margin-bottom: 30px; }}
        .session-id {{ color: #888; font-size: 0.9em; }}
        .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 20px; }}
        .card {{
            background: #252547;
            border-radius: 8px;
            padding: 20px;
            box-shadow: 0 4px 6px rgba(0,0,0,0.3);
        }}
        .card h3 {{ color: #b39ddb; margin-bottom: 15px; font-size: 1.1em; }}
        .stat {{ display: flex; justify-content: space-between; padding: 8px 0; border-bottom: 1px solid #333; }}
        .stat:last-child {{ border-bottom: none; }}
        .stat-label {{ color: #aaa; }}
        .stat-value {{ color: #fff; font-weight: 500; }}
        .stat-value.success {{ color: #4caf50; }}
        .stat-value.warning {{ color: #ff9800; }}
        .stat-value.error {{ color: #f44336; }}
        .progress-bar {{
            background: #333;
            border-radius: 4px;
            height: 24px;
            margin: 15px 0;
            overflow: hidden;
        }}
        .progress-fill {{
            background: linear-gradient(90deg, #4caf50, #8bc34a);
            height: 100%;
            display: flex;
            align-items: center;
            justify-content: center;
            font-weight: bold;
            font-size: 0.9em;
        }}
        .heatmap-container {{
            background: #1e1e3f;
            border-radius: 8px;
            padding: 20px;
            overflow-x: auto;
        }}
        .heatmap {{ display: inline-block; }}
        .legend {{
            display: flex;
            gap: 20px;
            margin-top: 15px;
            flex-wrap: wrap;
        }}
        .legend-item {{
            display: flex;
            align-items: center;
            gap: 8px;
            font-size: 0.9em;
        }}
        .legend-color {{
            width: 16px;
            height: 16px;
            border-radius: 2px;
        }}
        .timestamp {{ color: #666; font-size: 0.85em; margin-top: 30px; text-align: center; }}
    </style>
</head>
<body>
    <div class="container">
        <div class="header">
            <h1>Disk Rescue Report</h1>
            <div class="session-id">Session: {session_id}</div>
        </div>

        <div class="grid">
            <div class="card">
                <h3>Device Information</h3>
                <div class="stat">
                    <span class="stat-label">Path</span>
                    <span class="stat-value">{device_path}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Model</span>
                    <span class="stat-value">{device_model}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Serial</span>
                    <span class="stat-value">{device_serial}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Total Size</span>
                    <span class="stat-value">{total_bytes_fmt}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Sector Size</span>
                    <span class="stat-value">{sector_size} bytes</span>
                </div>
            </div>

            <div class="card">
                <h3>Recovery Progress</h3>
                <div class="progress-bar">
                    <div class="progress-fill" style="width: {percent_complete:.1}%">{percent_complete:.1}%</div>
                </div>
                <div class="stat">
                    <span class="stat-label">Sectors Recovered</span>
                    <span class="stat-value success">{sectors_ok}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Sectors Failed</span>
                    <span class="stat-value error">{sectors_failed}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Total Sectors</span>
                    <span class="stat-value">{total_sectors}</span>
                </div>
            </div>

            <div class="card">
                <h3>Chunk Statistics</h3>
                <div class="stat">
                    <span class="stat-label">Complete</span>
                    <span class="stat-value success">{chunks_complete}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Partial</span>
                    <span class="stat-value warning">{chunks_partial}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Failed</span>
                    <span class="stat-value error">{chunks_failed}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Pending</span>
                    <span class="stat-value">{chunks_pending}</span>
                </div>
                <div class="stat">
                    <span class="stat-label">Total</span>
                    <span class="stat-value">{total_chunks}</span>
                </div>
            </div>
        </div>

        <h2>Chunk Heatmap</h2>
        <div class="heatmap-container">
            <div class="heatmap">
{heatmap_svg}
            </div>
            <div class="legend">
                <div class="legend-item">
                    <div class="legend-color" style="background: #4CAF50;"></div>
                    <span>Complete</span>
                </div>
                <div class="legend-item">
                    <div class="legend-color" style="background: #FF9800;"></div>
                    <span>Partial</span>
                </div>
                <div class="legend-item">
                    <div class="legend-color" style="background: #F44336;"></div>
                    <span>Failed</span>
                </div>
                <div class="legend-item">
                    <div class="legend-color" style="background: #607D8B;"></div>
                    <span>Pending</span>
                </div>
            </div>
        </div>

        <div class="timestamp">
            Generated: {generated_at}
        </div>
    </div>
</body>
</html>"#,
        session_id = report.session_id,
        device_path = report.device_path,
        device_model = report.device_model.as_deref().unwrap_or("-"),
        device_serial = report.device_serial.as_deref().unwrap_or("-"),
        total_bytes_fmt = format_bytes(report.total_bytes),
        sector_size = report.sector_size,
        total_sectors = report.total_sectors,
        sectors_ok = report.sectors_ok,
        sectors_failed = report.sectors_failed,
        percent_complete = report.percent_complete,
        chunks_complete = report.chunks_complete,
        chunks_partial = report.chunks_partial,
        chunks_failed = report.chunks_failed,
        chunks_pending = report.chunks_pending,
        total_chunks = report.total_chunks,
        heatmap_svg = heatmap_svg,
        generated_at = report.generated_at.format("%Y-%m-%d %H:%M:%S UTC"),
    )
}

/// Generate text report
fn generate_text(report: &ReportData) -> String {
    format!(r#"Disk Rescue Report
==================

Session ID: {session_id}
Generated:  {generated_at}

Device Information
------------------
Path:        {device_path}
Model:       {device_model}
Serial:      {device_serial}
Total Size:  {total_bytes_fmt}
Sector Size: {sector_size} bytes

Recovery Progress
-----------------
Complete: {percent_complete:.1}%

Sectors:
  Recovered: {sectors_ok}
  Failed:    {sectors_failed}
  Total:     {total_sectors}

Chunks:
  Complete: {chunks_complete}
  Partial:  {chunks_partial}
  Failed:   {chunks_failed}
  Pending:  {chunks_pending}
  Total:    {total_chunks}
"#,
        session_id = report.session_id,
        generated_at = report.generated_at.format("%Y-%m-%d %H:%M:%S UTC"),
        device_path = report.device_path,
        device_model = report.device_model.as_deref().unwrap_or("-"),
        device_serial = report.device_serial.as_deref().unwrap_or("-"),
        total_bytes_fmt = format_bytes(report.total_bytes),
        sector_size = report.sector_size,
        total_sectors = report.total_sectors,
        sectors_ok = report.sectors_ok,
        sectors_failed = report.sectors_failed,
        percent_complete = report.percent_complete,
        chunks_complete = report.chunks_complete,
        chunks_partial = report.chunks_partial,
        chunks_failed = report.chunks_failed,
        chunks_pending = report.chunks_pending,
        total_chunks = report.total_chunks,
    )
}

/// Generate SVG heatmap for chunks
fn generate_chunk_heatmap(statuses: &[ChunkStatus]) -> String {
    if statuses.is_empty() {
        return String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="20"><text x="10" y="15" fill="#888">No chunks</text></svg>"##);
    }

    // Calculate grid dimensions
    // Aim for roughly 100 cells per row, adjust based on total
    let total = statuses.len();
    let width = if total <= 100 {
        total.min(20)
    } else if total <= 1000 {
        50
    } else {
        100
    };
    let height = (total + width - 1) / width;

    let cell_size = 8;
    let svg_width = width * cell_size;
    let svg_height = height * cell_size;

    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}">"#,
        svg_width, svg_height, svg_width, svg_height
    );

    for (i, status) in statuses.iter().enumerate() {
        let x = (i % width) * cell_size;
        let y = (i / width) * cell_size;
        let color = match status {
            ChunkStatus::Complete => "#4CAF50",   // Green
            ChunkStatus::Partial => "#FF9800",    // Orange
            ChunkStatus::Failed => "#F44336",     // Red
            ChunkStatus::Pending => "#607D8B",    // Gray-blue
            ChunkStatus::InProgress => "#2196F3", // Blue
        };

        svg.push_str(&format!(
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"><title>Chunk {} - {:?}</title></rect>"#,
            x, y, cell_size - 1, cell_size - 1, color, i, status
        ));
    }

    svg.push_str("</svg>");
    svg
}

/// Format bytes to human-readable string
fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;

    if bytes >= TB {
        format!("{:.2} TB", bytes as f64 / TB as f64)
    } else if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} bytes", bytes)
    }
}

/// Print report summary to console
pub fn print_report_summary(report: &ReportData, output_path: &Path) {
    println!();
    println!("Report generated successfully!");
    println!("==============================");
    println!("Output: {:?}", output_path);
    println!();
    println!("Session:    {}", report.session_id);
    println!("Device:     {}", report.device_path);
    println!("Progress:   {:.1}%", report.percent_complete);
    println!("Chunks:     {}/{} complete", report.chunks_complete, report.total_chunks);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(500), "500 bytes");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.00 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn test_generate_chunk_heatmap() {
        let statuses = vec![
            ChunkStatus::Complete,
            ChunkStatus::Complete,
            ChunkStatus::Partial,
            ChunkStatus::Failed,
            ChunkStatus::Pending,
        ];
        let svg = generate_chunk_heatmap(&statuses);
        assert!(svg.contains("svg"));
        assert!(svg.contains("#4CAF50")); // Complete color
        assert!(svg.contains("#FF9800")); // Partial color
        assert!(svg.contains("#F44336")); // Failed color
    }
}
