//! Sector heatmap visualization

use std::fmt::Write;

/// Sector status for heatmap coloring
#[derive(Debug, Clone, Copy)]
pub enum SectorHeatStatus {
    Pending,
    OkFirstAttempt,
    OkRetried { attempts: u8 },
    Uncertain { confidence: f32 },
    Failed,
    FilledZero,
}

impl SectorHeatStatus {
    /// Get color for this status
    pub fn color(&self) -> &'static str {
        match self {
            SectorHeatStatus::Pending => "#808080",           // Gray
            SectorHeatStatus::OkFirstAttempt => "#4CAF50",    // Green
            SectorHeatStatus::OkRetried { attempts } => {
                match attempts {
                    1 => "#4CAF50",   // Green
                    2 => "#8BC34A",   // Light green
                    3 => "#CDDC39",   // Lime
                    4 => "#FFEB3B",   // Yellow
                    _ => "#FFC107",   // Amber
                }
            }
            SectorHeatStatus::Uncertain { confidence } => {
                if *confidence > 0.7 {
                    "#FF9800"  // Orange
                } else if *confidence > 0.5 {
                    "#FF5722"  // Deep orange
                } else {
                    "#F44336"  // Red
                }
            }
            SectorHeatStatus::Failed => "#B71C1C",            // Dark red
            SectorHeatStatus::FilledZero => "#9C27B0",        // Purple
        }
    }
}

/// Generate SVG heatmap
pub fn generate_heatmap_svg(
    sectors: &[SectorHeatStatus],
    width: usize,
    cell_size: usize,
) -> String {
    let height = (sectors.len() + width - 1) / width;
    let svg_width = width * cell_size;
    let svg_height = height * cell_size;

    let mut svg = String::new();
    writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}">"#,
        svg_width, svg_height, svg_width, svg_height
    ).unwrap();

    for (i, status) in sectors.iter().enumerate() {
        let x = (i % width) * cell_size;
        let y = (i / width) * cell_size;
        let color = status.color();

        writeln!(
            svg,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
            x, y, cell_size, cell_size, color
        ).unwrap();
    }

    writeln!(svg, "</svg>").unwrap();
    svg
}
