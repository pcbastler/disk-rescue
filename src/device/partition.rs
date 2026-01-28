//! Partition table detection and parsing
//!
//! Supports MBR and GPT partition tables with recovery-friendly reading.

use std::fmt;
use std::time::Duration;

use anyhow::{bail, Result};
use tracing::{debug, info, warn};

use super::reader::{SectorReader, SectorReadResult};

/// MBR partition entry
#[derive(Debug, Clone)]
pub struct MbrPartition {
    /// Partition index (1-4)
    pub index: u8,
    /// Bootable flag
    pub bootable: bool,
    /// Partition type code
    pub partition_type: u8,
    /// Start sector (LBA)
    pub start_sector: u64,
    /// Size in sectors
    pub size_sectors: u64,
}

impl MbrPartition {
    /// Get human-readable partition type name
    pub fn type_name(&self) -> &'static str {
        match self.partition_type {
            0x00 => "Empty",
            0x01 => "FAT12",
            0x04 | 0x06 | 0x0E => "FAT16",
            0x05 | 0x0F => "Extended",
            0x07 => "NTFS/exFAT",
            0x0B | 0x0C => "FAT32",
            0x11 => "Hidden FAT12",
            0x14 | 0x16 | 0x1E => "Hidden FAT16",
            0x17 => "Hidden NTFS",
            0x1B | 0x1C => "Hidden FAT32",
            0x82 => "Linux swap",
            0x83 => "Linux",
            0x85 => "Linux extended",
            0x8E => "Linux LVM",
            0xA5 => "FreeBSD",
            0xA6 => "OpenBSD",
            0xA9 => "NetBSD",
            0xAF => "macOS HFS+",
            0xEE => "GPT protective",
            0xEF => "EFI System",
            0xFD => "Linux RAID",
            _ => "Unknown",
        }
    }

    /// End sector (inclusive)
    pub fn end_sector(&self) -> u64 {
        self.start_sector + self.size_sectors - 1
    }

    /// Size in bytes (assuming 512-byte sectors)
    pub fn size_bytes(&self, sector_size: u32) -> u64 {
        self.size_sectors * sector_size as u64
    }
}

impl fmt::Display for MbrPartition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let boot = if self.bootable { "*" } else { " " };
        write!(
            f,
            "{}{} {:12} sectors {}-{} ({})",
            self.index,
            boot,
            self.type_name(),
            self.start_sector,
            self.end_sector(),
            self.size_sectors
        )
    }
}

/// GPT partition entry
#[derive(Debug, Clone)]
pub struct GptPartition {
    /// Partition index (1-based)
    pub index: u32,
    /// Partition type GUID
    pub type_guid: [u8; 16],
    /// Unique partition GUID
    pub unique_guid: [u8; 16],
    /// Start sector (LBA)
    pub start_sector: u64,
    /// End sector (LBA, inclusive)
    pub end_sector: u64,
    /// Attribute flags
    pub flags: u64,
    /// Partition name (UTF-16LE decoded)
    pub name: String,
}

impl GptPartition {
    /// Get human-readable partition type name from GUID
    pub fn type_name(&self) -> &'static str {
        // Common partition type GUIDs (stored as little-endian)
        match &self.type_guid {
            // EFI System Partition
            [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B] => "EFI System",
            // Microsoft Basic Data (NTFS, FAT)
            [0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7] => "Microsoft Basic Data",
            // Microsoft Reserved
            [0x16, 0xE3, 0xC9, 0xE3, 0x5C, 0x0B, 0xB8, 0x4D, 0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE] => "Microsoft Reserved",
            // Linux filesystem
            [0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4] => "Linux filesystem",
            // Linux swap
            [0x6D, 0xFD, 0x57, 0x06, 0xAB, 0xA4, 0xC4, 0x43, 0x84, 0xE5, 0x09, 0x33, 0xC8, 0x4B, 0x4F, 0x4F] => "Linux swap",
            // Linux LVM
            [0x79, 0xD3, 0xD6, 0xE6, 0x07, 0xF5, 0xC2, 0x44, 0xA2, 0x3C, 0x23, 0x8F, 0x2A, 0x3D, 0xF9, 0x28] => "Linux LVM",
            // Linux RAID
            [0x0F, 0x88, 0x9D, 0xA1, 0xFC, 0x05, 0x3B, 0x4D, 0xA0, 0x06, 0x74, 0x3F, 0x0F, 0x84, 0x91, 0x1E] => "Linux RAID",
            // Linux /home
            [0x33, 0xE7, 0xA1, 0x93, 0x3C, 0x9C, 0x4A, 0x4E, 0xB7, 0x21, 0x62, 0x5E, 0x0A, 0x2D, 0x24, 0x00] => "Linux /home",
            // Linux /root (x86-64)
            [0x02, 0x65, 0x43, 0x4F, 0x25, 0xA0, 0x56, 0x4E, 0xB7, 0xA3, 0xD6, 0xC8, 0x82, 0x27, 0x6A, 0x83] => "Linux root (x86-64)",
            // BIOS boot
            [0x48, 0x61, 0x68, 0x21, 0x49, 0x64, 0x6F, 0x6E, 0x74, 0x4E, 0x65, 0x65, 0x64, 0x45, 0x46, 0x49] => "BIOS boot",
            // Apple HFS+
            [0x00, 0x53, 0x46, 0x48, 0x00, 0x00, 0xAA, 0x11, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC] => "Apple HFS+",
            // Apple APFS
            [0xEF, 0x57, 0x34, 0x7C, 0x00, 0x00, 0xAA, 0x11, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC] => "Apple APFS",
            _ => "Unknown",
        }
    }

    /// Size in sectors
    pub fn size_sectors(&self) -> u64 {
        self.end_sector - self.start_sector + 1
    }

    /// Size in bytes
    pub fn size_bytes(&self, sector_size: u32) -> u64 {
        self.size_sectors() * sector_size as u64
    }

    /// Format GUID as string
    pub fn format_guid(guid: &[u8; 16]) -> String {
        format!(
            "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            guid[3], guid[2], guid[1], guid[0],
            guid[5], guid[4],
            guid[7], guid[6],
            guid[8], guid[9],
            guid[10], guid[11], guid[12], guid[13], guid[14], guid[15]
        )
    }
}

impl fmt::Display for GptPartition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = if self.name.is_empty() {
            "-".to_string()
        } else {
            self.name.clone()
        };
        write!(
            f,
            "{:2} {:20} sectors {}-{} ({}) \"{}\"",
            self.index,
            self.type_name(),
            self.start_sector,
            self.end_sector,
            self.size_sectors(),
            name
        )
    }
}

/// GPT header information
#[derive(Debug, Clone)]
pub struct GptHeader {
    /// GPT revision
    pub revision: u32,
    /// Current LBA (should be 1)
    pub current_lba: u64,
    /// Backup header LBA
    pub backup_lba: u64,
    /// First usable LBA
    pub first_usable_lba: u64,
    /// Last usable LBA
    pub last_usable_lba: u64,
    /// Disk GUID
    pub disk_guid: [u8; 16],
    /// Number of partition entries
    pub partition_count: u32,
    /// Size of each partition entry
    pub entry_size: u32,
}

/// Detected partition table
#[derive(Debug, Clone)]
pub enum PartitionTable {
    /// MBR partition table
    Mbr {
        /// Disk signature
        disk_signature: u32,
        /// Partition entries
        partitions: Vec<MbrPartition>,
    },
    /// GPT partition table
    Gpt {
        /// GPT header
        header: GptHeader,
        /// Partition entries
        partitions: Vec<GptPartition>,
    },
    /// No partition table detected
    None,
}

impl PartitionTable {
    /// Get partition count
    pub fn partition_count(&self) -> usize {
        match self {
            PartitionTable::Mbr { partitions, .. } => partitions.len(),
            PartitionTable::Gpt { partitions, .. } => partitions.len(),
            PartitionTable::None => 0,
        }
    }

    /// Get partition by index (1-based)
    pub fn get_partition(&self, index: u32) -> Option<(u64, u64)> {
        match self {
            PartitionTable::Mbr { partitions, .. } => {
                partitions
                    .iter()
                    .find(|p| p.index as u32 == index)
                    .map(|p| (p.start_sector, p.end_sector()))
            }
            PartitionTable::Gpt { partitions, .. } => {
                partitions
                    .iter()
                    .find(|p| p.index == index)
                    .map(|p| (p.start_sector, p.end_sector))
            }
            PartitionTable::None => None,
        }
    }

    /// Check if this is a GPT table
    pub fn is_gpt(&self) -> bool {
        matches!(self, PartitionTable::Gpt { .. })
    }

    /// Check if this is an MBR table
    pub fn is_mbr(&self) -> bool {
        matches!(self, PartitionTable::Mbr { .. })
    }
}

impl fmt::Display for PartitionTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PartitionTable::Mbr { disk_signature, partitions } => {
                writeln!(f, "MBR Partition Table (Disk ID: 0x{:08X})", disk_signature)?;
                writeln!(f, "─────────────────────────────────────────────────")?;
                for p in partitions {
                    writeln!(f, "  {}", p)?;
                }
            }
            PartitionTable::Gpt { header, partitions } => {
                writeln!(f, "GPT Partition Table")?;
                writeln!(f, "Disk GUID: {}", GptPartition::format_guid(&header.disk_guid))?;
                writeln!(f, "─────────────────────────────────────────────────")?;
                for p in partitions {
                    writeln!(f, "  {}", p)?;
                }
            }
            PartitionTable::None => {
                writeln!(f, "No partition table detected")?;
            }
        }
        Ok(())
    }
}

/// Configuration for partition detection
#[derive(Debug, Clone)]
pub struct PartitionDetectConfig {
    /// Timeout for each read operation
    pub read_timeout: Duration,
    /// Number of read attempts per sector
    pub read_attempts: u32,
    /// Delay between retry attempts
    pub retry_delay: Duration,
}

impl Default for PartitionDetectConfig {
    fn default() -> Self {
        Self {
            read_timeout: Duration::from_secs(10),
            read_attempts: 3,
            retry_delay: Duration::from_millis(100),
        }
    }
}

/// Read a single sector with retries
fn read_sector_with_retry(
    reader: &mut SectorReader,
    sector: u64,
    config: &PartitionDetectConfig,
) -> Result<Vec<u8>> {
    let mut last_error = None;

    for attempt in 1..=config.read_attempts {
        debug!("Reading sector {} (attempt {}/{})", sector, attempt, config.read_attempts);

        match reader.read_sectors_with_timeout(sector, 1, config.read_timeout) {
            SectorReadResult::Ok(data) => {
                return Ok(data);
            }
            SectorReadResult::Timeout => {
                warn!("Sector {} read timed out (attempt {})", sector, attempt);
                last_error = Some("Timeout".to_string());
            }
            SectorReadResult::IoError(e) => {
                warn!("Sector {} I/O error (attempt {}): {}", sector, attempt, e);
                last_error = Some(format!("I/O error: {}", e));
            }
            SectorReadResult::DeviceLost => {
                warn!("Device lost while reading sector {}", sector);
                last_error = Some("Device lost".to_string());
            }
        }

        if attempt < config.read_attempts {
            std::thread::sleep(config.retry_delay);
        }
    }

    bail!(
        "Failed to read sector {} after {} attempts: {}",
        sector,
        config.read_attempts,
        last_error.unwrap_or_else(|| "Unknown error".to_string())
    )
}

/// Parse MBR partition table from sector 0 data
fn parse_mbr(data: &[u8]) -> Result<Option<(u32, Vec<MbrPartition>)>> {
    if data.len() < 512 {
        bail!("MBR data too short: {} bytes", data.len());
    }

    // Check boot signature (0x55 at 510, 0xAA at 511 = 0xAA55 little-endian)
    let signature = u16::from_le_bytes([data[510], data[511]]);
    if signature != 0xAA55 {
        debug!("Invalid MBR signature: 0x{:04X}", signature);
        return Ok(None);
    }

    // Get disk signature
    let disk_signature = u32::from_le_bytes([data[0x1B8], data[0x1B9], data[0x1BA], data[0x1BB]]);

    // Parse partition entries
    let mut partitions = Vec::new();
    for i in 0..4 {
        let offset = 0x1BE + i * 16;
        let entry = &data[offset..offset + 16];

        let bootable = entry[0] == 0x80;
        let partition_type = entry[4];
        let start_sector = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
        let size_sectors = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]);

        // Skip empty entries
        if partition_type == 0x00 || size_sectors == 0 {
            continue;
        }

        partitions.push(MbrPartition {
            index: (i + 1) as u8,
            bootable,
            partition_type,
            start_sector: start_sector as u64,
            size_sectors: size_sectors as u64,
        });
    }

    Ok(Some((disk_signature, partitions)))
}

/// Check if MBR is a GPT protective MBR
fn is_gpt_protective_mbr(partitions: &[MbrPartition]) -> bool {
    partitions.iter().any(|p| p.partition_type == 0xEE)
}

/// Parse GPT header from sector 1 data
fn parse_gpt_header(data: &[u8]) -> Result<Option<GptHeader>> {
    if data.len() < 92 {
        bail!("GPT header data too short: {} bytes", data.len());
    }

    // Check signature "EFI PART"
    if &data[0..8] != b"EFI PART" {
        debug!("Invalid GPT signature");
        return Ok(None);
    }

    let revision = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
    let header_size = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
    let current_lba = u64::from_le_bytes([
        data[24], data[25], data[26], data[27],
        data[28], data[29], data[30], data[31],
    ]);
    let backup_lba = u64::from_le_bytes([
        data[32], data[33], data[34], data[35],
        data[36], data[37], data[38], data[39],
    ]);
    let first_usable_lba = u64::from_le_bytes([
        data[40], data[41], data[42], data[43],
        data[44], data[45], data[46], data[47],
    ]);
    let last_usable_lba = u64::from_le_bytes([
        data[48], data[49], data[50], data[51],
        data[52], data[53], data[54], data[55],
    ]);

    let mut disk_guid = [0u8; 16];
    disk_guid.copy_from_slice(&data[56..72]);

    let partition_count = u32::from_le_bytes([data[80], data[81], data[82], data[83]]);
    let entry_size = u32::from_le_bytes([data[84], data[85], data[86], data[87]]);

    Ok(Some(GptHeader {
        revision,
        current_lba,
        backup_lba,
        first_usable_lba,
        last_usable_lba,
        disk_guid,
        partition_count,
        entry_size,
    }))
}

/// Parse GPT partition entries
fn parse_gpt_entries(
    reader: &mut SectorReader,
    header: &GptHeader,
    sector_size: u32,
    config: &PartitionDetectConfig,
) -> Result<Vec<GptPartition>> {
    let entries_per_sector = sector_size as u32 / header.entry_size;
    let sectors_needed = (header.partition_count + entries_per_sector - 1) / entries_per_sector;

    debug!(
        "Reading {} GPT entries ({} sectors, {} entries/sector)",
        header.partition_count, sectors_needed, entries_per_sector
    );

    let mut partitions = Vec::new();
    let mut entry_index = 0u32;

    // GPT entries start at sector 2
    for sector_offset in 0..sectors_needed {
        let sector = 2 + sector_offset as u64;
        let data = read_sector_with_retry(reader, sector, config)?;

        for i in 0..entries_per_sector {
            if entry_index >= header.partition_count {
                break;
            }

            let offset = (i * header.entry_size) as usize;
            let entry = &data[offset..offset + header.entry_size as usize];

            // Parse entry
            let mut type_guid = [0u8; 16];
            type_guid.copy_from_slice(&entry[0..16]);

            // Skip empty entries (all zeros in type GUID)
            if type_guid == [0u8; 16] {
                entry_index += 1;
                continue;
            }

            let mut unique_guid = [0u8; 16];
            unique_guid.copy_from_slice(&entry[16..32]);

            let start_lba = u64::from_le_bytes([
                entry[32], entry[33], entry[34], entry[35],
                entry[36], entry[37], entry[38], entry[39],
            ]);
            let end_lba = u64::from_le_bytes([
                entry[40], entry[41], entry[42], entry[43],
                entry[44], entry[45], entry[46], entry[47],
            ]);
            let flags = u64::from_le_bytes([
                entry[48], entry[49], entry[50], entry[51],
                entry[52], entry[53], entry[54], entry[55],
            ]);

            // Parse name (UTF-16LE, 72 bytes = 36 chars)
            let name_bytes = &entry[56..128];
            let name: String = name_bytes
                .chunks(2)
                .filter_map(|chunk| {
                    if chunk.len() == 2 {
                        let c = u16::from_le_bytes([chunk[0], chunk[1]]);
                        if c == 0 {
                            None
                        } else {
                            char::from_u32(c as u32)
                        }
                    } else {
                        None
                    }
                })
                .collect();

            partitions.push(GptPartition {
                index: entry_index + 1,
                type_guid,
                unique_guid,
                start_sector: start_lba,
                end_sector: end_lba,
                flags,
                name,
            });

            entry_index += 1;
        }
    }

    Ok(partitions)
}

/// Detect and parse partition table from a device
pub fn detect_partitions(
    reader: &mut SectorReader,
    sector_size: u32,
    config: &PartitionDetectConfig,
) -> Result<PartitionTable> {
    info!("Detecting partition table...");

    // Step 1: Read MBR (sector 0)
    let mbr_data = read_sector_with_retry(reader, 0, config)?;
    let mbr_result = parse_mbr(&mbr_data)?;

    // Step 2: Check for GPT
    let gpt_data = read_sector_with_retry(reader, 1, config)?;
    let gpt_header = parse_gpt_header(&gpt_data)?;

    // Step 3: Decide which table to use
    if let Some(header) = gpt_header {
        info!("GPT partition table detected");
        let partitions = parse_gpt_entries(reader, &header, sector_size, config)?;
        info!("Found {} GPT partitions", partitions.len());
        return Ok(PartitionTable::Gpt { header, partitions });
    }

    if let Some((disk_signature, partitions)) = mbr_result {
        if is_gpt_protective_mbr(&partitions) {
            warn!("GPT protective MBR found but GPT header invalid");
            return Ok(PartitionTable::None);
        }

        info!("MBR partition table detected");
        info!("Found {} MBR partitions", partitions.len());
        return Ok(PartitionTable::Mbr {
            disk_signature,
            partitions,
        });
    }

    info!("No partition table detected");
    Ok(PartitionTable::None)
}

/// Print partition table in a user-friendly format
pub fn print_partition_table(table: &PartitionTable, sector_size: u32) {
    match table {
        PartitionTable::Mbr { disk_signature, partitions } => {
            println!("Partition Table: MBR");
            println!("Disk Signature:  0x{:08X}", disk_signature);
            println!();
            println!("{:>3} {:>4} {:>12} {:>14} {:>14} {:>12}",
                "#", "Boot", "Type", "Start", "End", "Size");
            println!("{}", "─".repeat(70));
            for p in partitions {
                let size_gb = p.size_bytes(sector_size) as f64 / (1024.0 * 1024.0 * 1024.0);
                println!(
                    "{:>3} {:>4} {:>12} {:>14} {:>14} {:>9.2} GB",
                    p.index,
                    if p.bootable { "*" } else { "" },
                    p.type_name(),
                    p.start_sector,
                    p.end_sector(),
                    size_gb
                );
            }
        }
        PartitionTable::Gpt { header, partitions } => {
            println!("Partition Table: GPT");
            println!("Disk GUID:       {}", GptPartition::format_guid(&header.disk_guid));
            println!("Usable sectors:  {}-{}", header.first_usable_lba, header.last_usable_lba);
            println!();
            println!("{:>3} {:>20} {:>14} {:>14} {:>12} {}",
                "#", "Type", "Start", "End", "Size", "Name");
            println!("{}", "─".repeat(90));
            for p in partitions {
                let size_gb = p.size_bytes(sector_size) as f64 / (1024.0 * 1024.0 * 1024.0);
                println!(
                    "{:>3} {:>20} {:>14} {:>14} {:>9.2} GB \"{}\"",
                    p.index,
                    p.type_name(),
                    p.start_sector,
                    p.end_sector,
                    size_gb,
                    p.name
                );
            }
        }
        PartitionTable::None => {
            println!("No partition table detected");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mbr_type_names() {
        let p = MbrPartition {
            index: 1,
            bootable: false,
            partition_type: 0x83,
            start_sector: 2048,
            size_sectors: 1000000,
        };
        assert_eq!(p.type_name(), "Linux");

        let p2 = MbrPartition {
            index: 2,
            bootable: true,
            partition_type: 0x07,
            start_sector: 2048,
            size_sectors: 1000000,
        };
        assert_eq!(p2.type_name(), "NTFS/exFAT");
    }

    #[test]
    fn test_mbr_end_sector() {
        let p = MbrPartition {
            index: 1,
            bootable: false,
            partition_type: 0x83,
            start_sector: 2048,
            size_sectors: 1000,
        };
        assert_eq!(p.end_sector(), 3047);
    }

    #[test]
    fn test_gpt_size_sectors() {
        let p = GptPartition {
            index: 1,
            type_guid: [0; 16],
            unique_guid: [0; 16],
            start_sector: 2048,
            end_sector: 1000000,
            flags: 0,
            name: "Test".to_string(),
        };
        assert_eq!(p.size_sectors(), 1000000 - 2048 + 1);
    }

    #[test]
    fn test_parse_mbr_invalid_signature() {
        let mut data = vec![0u8; 512];
        // No valid signature
        data[510] = 0x00;
        data[511] = 0x00;

        let result = parse_mbr(&data).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_mbr_valid() {
        let mut data = vec![0u8; 512];
        // Valid signature
        data[510] = 0x55;
        data[511] = 0xAA;

        // Disk signature
        data[0x1B8] = 0x12;
        data[0x1B9] = 0x34;
        data[0x1BA] = 0x56;
        data[0x1BB] = 0x78;

        // First partition entry at 0x1BE
        data[0x1BE] = 0x80; // bootable
        data[0x1BE + 4] = 0x83; // Linux type
        // Start sector = 2048 (0x800)
        data[0x1BE + 8] = 0x00;
        data[0x1BE + 9] = 0x08;
        data[0x1BE + 10] = 0x00;
        data[0x1BE + 11] = 0x00;
        // Size = 1000000 (0xF4240)
        data[0x1BE + 12] = 0x40;
        data[0x1BE + 13] = 0x42;
        data[0x1BE + 14] = 0x0F;
        data[0x1BE + 15] = 0x00;

        let result = parse_mbr(&data).unwrap();
        assert!(result.is_some());

        let (sig, partitions) = result.unwrap();
        assert_eq!(sig, 0x78563412);
        assert_eq!(partitions.len(), 1);
        assert!(partitions[0].bootable);
        assert_eq!(partitions[0].partition_type, 0x83);
        assert_eq!(partitions[0].start_sector, 2048);
        assert_eq!(partitions[0].size_sectors, 1000000);
    }

    #[test]
    fn test_parse_gpt_header_invalid() {
        let data = vec![0u8; 512];
        let result = parse_gpt_header(&data).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_gpt_header_valid() {
        let mut data = vec![0u8; 512];
        // Signature
        data[0..8].copy_from_slice(b"EFI PART");
        // Revision
        data[8..12].copy_from_slice(&[0x00, 0x00, 0x01, 0x00]);
        // Header size
        data[12..16].copy_from_slice(&92u32.to_le_bytes());
        // Current LBA
        data[24..32].copy_from_slice(&1u64.to_le_bytes());
        // Backup LBA
        data[32..40].copy_from_slice(&100000u64.to_le_bytes());
        // First usable LBA
        data[40..48].copy_from_slice(&34u64.to_le_bytes());
        // Last usable LBA
        data[48..56].copy_from_slice(&99966u64.to_le_bytes());
        // Partition count
        data[80..84].copy_from_slice(&128u32.to_le_bytes());
        // Entry size
        data[84..88].copy_from_slice(&128u32.to_le_bytes());

        let result = parse_gpt_header(&data).unwrap();
        assert!(result.is_some());

        let header = result.unwrap();
        assert_eq!(header.revision, 0x00010000);
        assert_eq!(header.current_lba, 1);
        assert_eq!(header.backup_lba, 100000);
        assert_eq!(header.partition_count, 128);
        assert_eq!(header.entry_size, 128);
    }

    #[test]
    fn test_is_gpt_protective_mbr() {
        let partitions = vec![MbrPartition {
            index: 1,
            bootable: false,
            partition_type: 0xEE, // GPT protective
            start_sector: 1,
            size_sectors: 0xFFFFFFFF,
        }];
        assert!(is_gpt_protective_mbr(&partitions));

        let partitions2 = vec![MbrPartition {
            index: 1,
            bootable: false,
            partition_type: 0x83, // Linux
            start_sector: 2048,
            size_sectors: 1000000,
        }];
        assert!(!is_gpt_protective_mbr(&partitions2));
    }

    #[test]
    fn test_partition_table_get_partition() {
        let table = PartitionTable::Mbr {
            disk_signature: 0x12345678,
            partitions: vec![
                MbrPartition {
                    index: 1,
                    bootable: true,
                    partition_type: 0x83,
                    start_sector: 2048,
                    size_sectors: 1000000,
                },
                MbrPartition {
                    index: 2,
                    bootable: false,
                    partition_type: 0x82,
                    start_sector: 1002048,
                    size_sectors: 500000,
                },
            ],
        };

        let p1 = table.get_partition(1);
        assert!(p1.is_some());
        let (start, end) = p1.unwrap();
        assert_eq!(start, 2048);
        assert_eq!(end, 1002047);

        let p2 = table.get_partition(2);
        assert!(p2.is_some());

        let p3 = table.get_partition(3);
        assert!(p3.is_none());
    }
}
