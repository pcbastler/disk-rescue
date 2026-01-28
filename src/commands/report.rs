//! Report command - generate HTML/JSON/text reports

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::load_session;
use crate::report::{
    generate_report, write_html_report, write_json_report, write_text_report,
    print_report_summary, ReportOptions, ReportFormat,
};

pub fn run(
    directory: Option<PathBuf>,
    output: Option<PathBuf>,
    format: String,
    include_timeline: bool,
) -> Result<()> {
    let session = load_session(directory)?;

    info!("Generating report for {:?}", session.output_dir);

    let report_format = match format.to_lowercase().as_str() {
        "json" => ReportFormat::Json,
        "text" | "txt" => ReportFormat::Text,
        _ => ReportFormat::Html,
    };

    let options = ReportOptions {
        include_timeline,
        format: report_format,
    };

    let report = generate_report(&session.output_dir, options)?;

    // Determine output path
    let output_path = output.unwrap_or_else(|| {
        let ext = match report_format {
            ReportFormat::Html => "html",
            ReportFormat::Json => "json",
            ReportFormat::Text => "txt",
        };
        let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
        session.output_dir.join("reports").join(format!("report_{}.{}", timestamp, ext))
    });

    // Create reports directory if needed
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // Write report
    match report_format {
        ReportFormat::Html => write_html_report(&report, &output_path)?,
        ReportFormat::Json => write_json_report(&report, &output_path)?,
        ReportFormat::Text => write_text_report(&report, &output_path)?,
    }

    print_report_summary(&report, &output_path);

    Ok(())
}
