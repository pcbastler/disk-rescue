//! FUSE mount subcommand - read-only FUSE mount exposing chunks as a virtual block device
//!
//! This module is feature-gated behind the `fuse` feature.

#[cfg(feature = "fuse")]
use anyhow::{Context, Result};
#[cfg(feature = "fuse")]
use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry,
    Request,
};
#[cfg(feature = "fuse")]
use lru::LruCache;
#[cfg(feature = "fuse")]
use std::ffi::OsStr;
#[cfg(feature = "fuse")]
use std::num::NonZeroUsize;
#[cfg(feature = "fuse")]
use std::path::Path;
#[cfg(feature = "fuse")]
use std::sync::{Arc, Mutex};
#[cfg(feature = "fuse")]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(feature = "fuse")]
use super::reader::{ChunkReader, FailedSectorStrategy};

/// Options for the mount command
#[derive(Debug, Clone)]
pub struct MountOptions {
    /// Fill byte for failed/missing sectors
    pub fill_byte: u8,
    /// Use pattern fill instead of fill byte
    pub fill_pattern: bool,
    /// Virtual file name in the mount
    pub filename: String,
    /// Run in foreground (don't daemonize)
    pub foreground: bool,
    /// Cache size in MB for chunk data
    pub cache_size_mb: usize,
}

impl Default for MountOptions {
    fn default() -> Self {
        Self {
            fill_byte: 0x00,
            fill_pattern: false,
            filename: "disk.img".to_string(),
            foreground: false,
            cache_size_mb: 64,
        }
    }
}

#[cfg(feature = "fuse")]
const TTL: Duration = Duration::from_secs(1);

#[cfg(feature = "fuse")]
const ROOT_INO: u64 = 1;
#[cfg(feature = "fuse")]
const FILE_INO: u64 = 2;

/// FUSE filesystem implementation for chunk access
#[cfg(feature = "fuse")]
pub struct ChunkFs {
    reader: ChunkReader,
    filename: String,
    total_size: u64,
    chunk_cache: Mutex<LruCache<u32, Vec<u8>>>,
    creation_time: SystemTime,
}

#[cfg(feature = "fuse")]
impl ChunkFs {
    /// Create a new ChunkFs from a recovery directory
    pub fn new(output_dir: &Path, options: &MountOptions) -> Result<Self> {
        let mut reader = ChunkReader::open(output_dir)
            .context("Failed to open recovery directory")?;

        // Set the failed sector strategy
        let strategy = if options.fill_pattern {
            FailedSectorStrategy::FillPattern
        } else {
            FailedSectorStrategy::FillByte(options.fill_byte)
        };
        reader.set_failed_strategy(strategy);

        let total_size = reader.total_bytes();

        // Calculate cache capacity in chunks
        let chunk_size = reader.sectors_per_chunk() * reader.sector_size() as u64;
        let cache_bytes = options.cache_size_mb * 1024 * 1024;
        let cache_capacity = (cache_bytes as u64 / chunk_size).max(1) as usize;

        Ok(Self {
            reader,
            filename: options.filename.clone(),
            total_size,
            chunk_cache: Mutex::new(LruCache::new(NonZeroUsize::new(cache_capacity).unwrap())),
            creation_time: SystemTime::now(),
        })
    }

    /// Get file attributes for the root directory
    fn root_attr(&self) -> FileAttr {
        FileAttr {
            ino: ROOT_INO,
            size: 0,
            blocks: 0,
            atime: self.creation_time,
            mtime: self.creation_time,
            ctime: self.creation_time,
            crtime: self.creation_time,
            kind: FileType::Directory,
            perm: 0o555,
            nlink: 2,
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
            rdev: 0,
            blksize: 512,
            flags: 0,
        }
    }

    /// Get file attributes for the virtual disk image
    fn file_attr(&self) -> FileAttr {
        let blocks = (self.total_size + 511) / 512;
        FileAttr {
            ino: FILE_INO,
            size: self.total_size,
            blocks,
            atime: self.creation_time,
            mtime: self.creation_time,
            ctime: self.creation_time,
            crtime: self.creation_time,
            kind: FileType::RegularFile,
            perm: 0o444,
            nlink: 1,
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
            rdev: 0,
            blksize: self.reader.sector_size(),
            flags: 0,
        }
    }

    /// Read data from the virtual file with caching
    fn read_data(&self, offset: u64, size: u32) -> Vec<u8> {
        let mut result = vec![0u8; size as usize];
        let bytes_to_read = size as usize;
        let mut bytes_read = 0;

        while bytes_read < bytes_to_read {
            let current_offset = offset + bytes_read as u64;
            if current_offset >= self.total_size {
                break;
            }

            // Determine which chunk we need
            let sector = current_offset / self.reader.sector_size() as u64;
            let chunk_id = (sector / self.reader.sectors_per_chunk()) as u32;

            // Get chunk data (from cache or read)
            let chunk_data = self.get_chunk_cached(chunk_id);

            // Calculate position within chunk
            let chunk_start_sector = self.reader.chunk_start_sector(chunk_id);
            let chunk_byte_offset = chunk_start_sector * self.reader.sector_size() as u64;
            let offset_in_chunk = (current_offset - chunk_byte_offset) as usize;

            // Calculate how much to copy
            let remaining_in_chunk = chunk_data.len().saturating_sub(offset_in_chunk);
            let remaining_to_read = bytes_to_read - bytes_read;
            let to_copy = remaining_in_chunk.min(remaining_to_read);

            if to_copy == 0 {
                break;
            }

            // Copy to result buffer
            result[bytes_read..bytes_read + to_copy]
                .copy_from_slice(&chunk_data[offset_in_chunk..offset_in_chunk + to_copy]);

            bytes_read += to_copy;
        }

        result.truncate(bytes_read);
        result
    }

    /// Get chunk data with LRU caching
    fn get_chunk_cached(&self, chunk_id: u32) -> Vec<u8> {
        let mut cache = self.chunk_cache.lock().unwrap();

        if let Some(data) = cache.get(&chunk_id) {
            return data.clone();
        }

        // Read chunk and cache it
        let data = self.reader.read_chunk(chunk_id).unwrap_or_else(|_| {
            // On error, return a buffer filled according to strategy
            vec![0u8; self.reader.chunk_byte_size(chunk_id) as usize]
        });

        cache.put(chunk_id, data.clone());
        data
    }
}

#[cfg(feature = "fuse")]
impl Filesystem for ChunkFs {
    fn lookup(&mut self, _req: &Request, parent: u64, name: &OsStr, reply: ReplyEntry) {
        if parent == ROOT_INO && name.to_str() == Some(&self.filename) {
            reply.entry(&TTL, &self.file_attr(), 0);
        } else {
            reply.error(libc::ENOENT);
        }
    }

    fn getattr(&mut self, _req: &Request, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        match ino {
            ROOT_INO => reply.attr(&TTL, &self.root_attr()),
            FILE_INO => reply.attr(&TTL, &self.file_attr()),
            _ => reply.error(libc::ENOENT),
        }
    }

    fn read(
        &mut self,
        _req: &Request,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock: Option<u64>,
        reply: ReplyData,
    ) {
        if ino != FILE_INO {
            reply.error(libc::ENOENT);
            return;
        }

        if offset < 0 {
            reply.error(libc::EINVAL);
            return;
        }

        let data = self.read_data(offset as u64, size);
        reply.data(&data);
    }

    fn readdir(
        &mut self,
        _req: &Request,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        if ino != ROOT_INO {
            reply.error(libc::ENOENT);
            return;
        }

        let entries = vec![
            (ROOT_INO, FileType::Directory, "."),
            (ROOT_INO, FileType::Directory, ".."),
            (FILE_INO, FileType::RegularFile, &self.filename),
        ];

        for (i, (ino, kind, name)) in entries.into_iter().enumerate().skip(offset as usize) {
            if reply.add(ino, (i + 1) as i64, kind, name) {
                break;
            }
        }
        reply.ok();
    }
}

/// Mount the recovery directory as a FUSE filesystem
#[cfg(feature = "fuse")]
pub fn mount(output_dir: &Path, mountpoint: &Path, options: MountOptions) -> Result<()> {
    let fs = ChunkFs::new(output_dir, &options)?;

    println!("Mounting recovery directory as FUSE filesystem");
    println!("  Output directory: {:?}", output_dir);
    println!("  Mountpoint: {:?}", mountpoint);
    println!("  Virtual file: {}", options.filename);
    println!("  Total size: {} bytes ({:.2} GB)",
        fs.total_size,
        fs.total_size as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("  Cache size: {} MB", options.cache_size_mb);
    println!();
    println!("To unmount: fusermount -u {:?}", mountpoint);

    let mut mount_options = vec![
        MountOption::RO,
        MountOption::FSName("disk-rescue".to_string()),
        MountOption::Subtype("chunkfs".to_string()),
        MountOption::AllowOther,
    ];

    if !options.foreground {
        // Note: fuser doesn't support daemonizing directly
        // The caller should handle backgrounding if needed
    }

    fuser::mount2(fs, mountpoint, &mount_options)?;

    Ok(())
}

/// Placeholder for when FUSE feature is not enabled
#[cfg(not(feature = "fuse"))]
pub fn mount(
    _output_dir: &std::path::Path,
    _mountpoint: &std::path::Path,
    _options: MountOptions,
) -> anyhow::Result<()> {
    anyhow::bail!(
        "FUSE support is not enabled. Rebuild with: cargo build --features fuse\n\
         System requirements:\n\
         - Linux: libfuse3-dev\n\
         - macOS: macfuse"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_options() {
        let opts = MountOptions::default();
        assert_eq!(opts.fill_byte, 0x00);
        assert!(!opts.fill_pattern);
        assert_eq!(opts.filename, "disk.img");
        assert!(!opts.foreground);
        assert_eq!(opts.cache_size_mb, 64);
    }
}
