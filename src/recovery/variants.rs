//! Sector Variant Storage
//!
//! Stores multiple read attempts for uncertain sectors.
//! Never deletes variants - only adds new ones.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Sha256, Digest};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{debug, info};

/// Index of all variants for a sector
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectorVariantIndex {
    /// Sector number
    pub sector: u64,
    /// All variants stored
    pub variants: Vec<VariantInfo>,
    /// Currently chosen variant (index into variants)
    pub chosen: Option<usize>,
    /// Confidence in the chosen variant (0.0 - 1.0)
    pub confidence: f32,
}

/// Information about a single variant
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariantInfo {
    /// Variant number (0-based)
    pub variant_id: u8,
    /// SHA256 hash of the data
    pub checksum: [u8; 32],
    /// When this variant was read
    pub read_at: DateTime<Utc>,
    /// Which pass produced this variant
    pub pass_number: u8,
    /// Read duration in milliseconds
    pub read_duration_ms: u64,
    /// Number of retries before successful read
    pub retries: u8,
    /// How many times this exact data was read
    pub read_count: u32,
}

/// Manages variant storage for a recovery session
pub struct VariantStore {
    variants_dir: PathBuf,
    index_path: PathBuf,
    /// In-memory index: sector -> variant index
    index: HashMap<u64, SectorVariantIndex>,
}

impl VariantStore {
    /// Open or create a variant store
    pub fn open(output_dir: &Path) -> Result<Self> {
        let variants_dir = output_dir.join("variants");
        let index_path = variants_dir.join("index.json");

        fs::create_dir_all(&variants_dir)?;

        let index = if index_path.exists() {
            let content = fs::read_to_string(&index_path)?;
            serde_json::from_str(&content)?
        } else {
            HashMap::new()
        };

        Ok(Self {
            variants_dir,
            index_path,
            index,
        })
    }

    /// Save the index
    pub fn save_index(&self) -> Result<()> {
        let content = serde_json::to_string_pretty(&self.index)?;
        fs::write(&self.index_path, content)?;
        Ok(())
    }

    /// Store a variant for a sector (never overwrites existing)
    pub fn store_variant(
        &mut self,
        sector: u64,
        data: &[u8],
        pass_number: u8,
        read_duration_ms: u64,
        retries: u8,
    ) -> Result<StoreResult> {
        // Compute checksum
        let mut hasher = Sha256::new();
        hasher.update(data);
        let checksum: [u8; 32] = hasher.finalize().into();

        // Get or create sector index
        let sector_index = self.index.entry(sector).or_insert_with(|| {
            SectorVariantIndex {
                sector,
                variants: Vec::new(),
                chosen: None,
                confidence: 0.0,
            }
        });

        // Check if we already have this exact data
        for (idx, variant) in sector_index.variants.iter_mut().enumerate() {
            if variant.checksum == checksum {
                // Same data - increment count
                variant.read_count += 1;
                let variant_id = variant.variant_id;
                let read_count = variant.read_count;
                debug!(
                    "Sector {}: variant {} seen {} times",
                    sector, idx, read_count
                );

                // Update confidence based on read counts
                drop(sector_index); // Release borrow
                self.update_confidence(sector);

                return Ok(StoreResult::ExistingVariant {
                    variant_id,
                    read_count,
                });
            }
        }

        // New variant - store it
        let variant_id = sector_index.variants.len() as u8;
        let variant_filename = format!("{:012}_{:02}.bin", sector, variant_id);
        let variant_path = self.variants_dir.join(&variant_filename);

        let mut file = File::create(&variant_path)
            .with_context(|| format!("Failed to create variant file: {:?}", variant_path))?;
        file.write_all(data)?;
        file.sync_all()?;

        let variant_info = VariantInfo {
            variant_id,
            checksum,
            read_at: Utc::now(),
            pass_number,
            read_duration_ms,
            retries,
            read_count: 1,
        };

        sector_index.variants.push(variant_info);
        let total_variants = sector_index.variants.len() as u8;

        info!(
            "Sector {}: stored new variant {} (total: {})",
            sector, variant_id, total_variants
        );

        // Update confidence
        drop(sector_index); // Release borrow
        self.update_confidence(sector);

        Ok(StoreResult::NewVariant {
            variant_id,
            total_variants,
        })
    }

    /// Update confidence for a sector based on variant distribution
    fn update_confidence(&mut self, sector: u64) {
        if let Some(index) = self.index.get_mut(&sector) {
            let total_reads: u32 = index.variants.iter().map(|v| v.read_count).sum();

            if total_reads == 0 {
                index.confidence = 0.0;
                index.chosen = None;
                return;
            }

            // Find variant with most reads
            let (best_idx, best_variant) = index.variants.iter()
                .enumerate()
                .max_by_key(|(_, v)| v.read_count)
                .unwrap();

            // Confidence = proportion of reads that got this result
            index.confidence = best_variant.read_count as f32 / total_reads as f32;
            index.chosen = Some(best_idx);
        }
    }

    /// Get the chosen variant data for a sector
    pub fn get_chosen_variant(&self, sector: u64) -> Result<Option<Vec<u8>>> {
        let Some(index) = self.index.get(&sector) else {
            return Ok(None);
        };

        let Some(chosen_idx) = index.chosen else {
            return Ok(None);
        };

        let variant = &index.variants[chosen_idx];
        let variant_filename = format!("{:012}_{:02}.bin", sector, variant.variant_id);
        let variant_path = self.variants_dir.join(&variant_filename);

        if variant_path.exists() {
            let data = fs::read(&variant_path)?;
            Ok(Some(data))
        } else {
            Ok(None)
        }
    }

    /// Get confidence for a sector
    pub fn get_confidence(&self, sector: u64) -> f32 {
        self.index.get(&sector).map(|i| i.confidence).unwrap_or(0.0)
    }

    /// Get variant count for a sector
    pub fn variant_count(&self, sector: u64) -> u8 {
        self.index.get(&sector).map(|i| i.variants.len() as u8).unwrap_or(0)
    }

    /// Get all sectors with variants
    pub fn sectors_with_variants(&self) -> Vec<u64> {
        let mut sectors: Vec<u64> = self.index.keys().copied().collect();
        sectors.sort();
        sectors
    }

    /// Get variant index for a sector
    pub fn get_sector_index(&self, sector: u64) -> Option<&SectorVariantIndex> {
        self.index.get(&sector)
    }

    /// Get statistics
    pub fn statistics(&self) -> VariantStats {
        let total_sectors = self.index.len() as u64;
        let total_variants: u64 = self.index.values()
            .map(|i| i.variants.len() as u64)
            .sum();

        let high_confidence = self.index.values()
            .filter(|i| i.confidence >= 0.66)
            .count() as u64;

        let low_confidence = self.index.values()
            .filter(|i| i.confidence < 0.66 && i.confidence > 0.0)
            .count() as u64;

        VariantStats {
            total_sectors,
            total_variants,
            high_confidence,
            low_confidence,
            average_confidence: if total_sectors > 0 {
                self.index.values().map(|i| i.confidence).sum::<f32>() / total_sectors as f32
            } else {
                0.0
            },
        }
    }
}

/// Result of storing a variant
#[derive(Debug)]
pub enum StoreResult {
    NewVariant {
        variant_id: u8,
        total_variants: u8,
    },
    ExistingVariant {
        variant_id: u8,
        read_count: u32,
    },
}

/// Statistics about stored variants
#[derive(Debug, Clone)]
pub struct VariantStats {
    pub total_sectors: u64,
    pub total_variants: u64,
    pub high_confidence: u64,
    pub low_confidence: u64,
    pub average_confidence: f32,
}

/// Export uncertain sectors to a text file
pub fn export_uncertain_sectors(
    variant_store: &VariantStore,
    output_path: &Path,
    threshold: f32,
) -> Result<u64> {
    let mut file = File::create(output_path)?;
    let mut count = 0u64;

    writeln!(file, "# Uncertain Sectors (confidence < {:.0}%)", threshold * 100.0)?;
    writeln!(file, "# Format: sector_number confidence variants_count")?;
    writeln!(file, "#")?;

    for sector in variant_store.sectors_with_variants() {
        if let Some(index) = variant_store.get_sector_index(sector) {
            if index.confidence < threshold {
                writeln!(
                    file,
                    "{} {:.2} {}",
                    sector,
                    index.confidence,
                    index.variants.len()
                )?;
                count += 1;
            }
        }
    }

    Ok(count)
}

/// Export failed sectors to a text file
pub fn export_failed_sectors(
    meta_dir: &Path,
    output_path: &Path,
) -> Result<u64> {
    let mut file = File::create(output_path)?;
    let mut count = 0u64;

    writeln!(file, "# Failed Sectors")?;
    writeln!(file, "# Sectors that could not be read after all attempts")?;
    writeln!(file, "#")?;

    // Read all metadata files
    let mut entries: Vec<_> = fs::read_dir(meta_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "json"))
        .collect();
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let content = fs::read_to_string(entry.path())?;
        if let Ok(meta) = serde_json::from_str::<crate::chunk::ChunkMeta>(&content) {
            for sector in &meta.sectors_failed {
                writeln!(file, "{}", sector)?;
                count += 1;
            }
        }
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_variant_store() {
        let temp_dir = TempDir::new().unwrap();
        let mut store = VariantStore::open(temp_dir.path()).unwrap();

        // Store first variant
        let result = store.store_variant(100, b"data1", 1, 10, 0).unwrap();
        assert!(matches!(result, StoreResult::NewVariant { variant_id: 0, .. }));

        // Store same data again
        let result = store.store_variant(100, b"data1", 1, 10, 0).unwrap();
        assert!(matches!(result, StoreResult::ExistingVariant { read_count: 2, .. }));

        // Store different data
        let result = store.store_variant(100, b"data2", 1, 10, 0).unwrap();
        assert!(matches!(result, StoreResult::NewVariant { variant_id: 1, .. }));

        // Check counts
        assert_eq!(store.variant_count(100), 2);

        // Check confidence (2 reads of data1, 1 read of data2)
        assert!(store.get_confidence(100) > 0.6);
    }
}
