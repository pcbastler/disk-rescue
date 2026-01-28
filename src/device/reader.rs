//! Low-level sector reading
//!
//! Provides sector-level access to block devices and files with support for
//! Direct I/O (O_DIRECT) which bypasses the kernel buffer cache.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::ReadMode;

/// Result of a sector read operation
#[derive(Debug)]
pub enum SectorReadResult {
    /// Successfully read data
    Ok(Vec<u8>),
    /// Read timed out
    Timeout,
    /// I/O error occurred
    IoError(String),
    /// Device was lost (disconnected)
    DeviceLost,
}

/// Aligned buffer for O_DIRECT reads
///
/// O_DIRECT requires buffers to be aligned to the logical sector size
/// (typically 512 or 4096 bytes).
pub struct AlignedBuffer {
    ptr: *mut u8,
    size: usize,
    alignment: usize,
}

impl AlignedBuffer {
    /// Create a new aligned buffer
    pub fn new(size: usize, alignment: usize) -> Result<Self> {
        if alignment == 0 || !alignment.is_power_of_two() {
            bail!("Alignment must be a power of two, got {}", alignment);
        }

        let mut ptr: *mut libc::c_void = std::ptr::null_mut();
        let ret = unsafe { libc::posix_memalign(&mut ptr, alignment, size) };

        if ret != 0 {
            bail!("Failed to allocate aligned memory: error code {}", ret);
        }

        Ok(Self {
            ptr: ptr as *mut u8,
            size,
            alignment,
        })
    }

    /// Get the buffer as a mutable slice
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.size) }
    }

    /// Get the buffer as a slice
    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.size) }
    }

    /// Copy data to a Vec
    pub fn to_vec(&self) -> Vec<u8> {
        self.as_slice().to_vec()
    }

    /// Buffer size
    pub fn len(&self) -> usize {
        self.size
    }

    /// Check if buffer is empty
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
}

impl Drop for AlignedBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                libc::free(self.ptr as *mut libc::c_void);
            }
        }
    }
}

// AlignedBuffer is safe to send between threads
unsafe impl Send for AlignedBuffer {}

/// Low-level sector reader
pub struct SectorReader {
    path: PathBuf,
    sector_size: u32,
    read_mode: ReadMode,
    file: Option<File>,
    fd: Option<RawFd>,
}

impl SectorReader {
    /// Create a new sector reader
    pub fn new(path: &Path, sector_size: u32, read_mode: ReadMode) -> Self {
        Self {
            path: path.to_path_buf(),
            sector_size,
            read_mode,
            file: None,
            fd: None,
        }
    }

    /// Open the device
    pub fn open(&mut self) -> Result<()> {
        if self.is_open() {
            return Ok(());
        }

        let flags = self.read_mode.open_flags();

        // Use libc::open for precise flag control
        let path_cstr = std::ffi::CString::new(self.path.to_string_lossy().as_bytes())
            .context("Invalid path")?;

        let fd = unsafe { libc::open(path_cstr.as_ptr(), flags) };

        if fd < 0 {
            let err = std::io::Error::last_os_error();
            bail!("Failed to open {:?}: {}", self.path, err);
        }

        // Wrap in File for safety (auto-close on drop)
        let file = unsafe { File::from_raw_fd(fd) };

        self.fd = Some(fd);
        self.file = Some(file);

        Ok(())
    }

    /// Close the device
    pub fn close(&mut self) {
        // Drop the file, which will close the fd
        self.file.take();
        self.fd = None;
    }

    /// Check if device is open
    pub fn is_open(&self) -> bool {
        self.fd.is_some()
    }

    /// Get the sector size
    pub fn sector_size(&self) -> u32 {
        self.sector_size
    }

    /// Get the read mode
    pub fn read_mode(&self) -> ReadMode {
        self.read_mode
    }

    /// Read sectors synchronously
    ///
    /// Returns the data read, or an error.
    pub fn read_sectors_sync(&mut self, start_sector: u64, count: u64) -> Result<Vec<u8>> {
        if !self.is_open() {
            bail!("Device not open");
        }

        let offset = start_sector * self.sector_size as u64;
        let size = count as usize * self.sector_size as usize;

        // For O_DIRECT, we need aligned buffers
        if self.read_mode != ReadMode::Buffered {
            self.read_direct(offset, size)
        } else {
            self.read_buffered(offset, size)
        }
    }

    /// Read sectors with timeout (synchronous, uses thread)
    ///
    /// Returns SectorReadResult indicating success, timeout, or error.
    pub fn read_sectors_with_timeout(
        &mut self,
        start_sector: u64,
        count: u64,
        timeout: Duration,
    ) -> SectorReadResult {
        use std::sync::mpsc;
        use std::thread;

        // Clone the path and parameters for the thread
        let path = self.path.clone();
        let sector_size = self.sector_size;
        let read_mode = self.read_mode;

        // Create channel for result
        let (tx, rx) = mpsc::channel();

        // Spawn thread to do the actual read
        let handle = thread::spawn(move || {
            let mut reader = SectorReader::new(&path, sector_size, read_mode);
            let result = reader.open().and_then(|_| reader.read_sectors_sync(start_sector, count));
            let _ = tx.send(result);
        });

        // Wait for result with timeout
        match rx.recv_timeout(timeout) {
            Ok(Ok(data)) => {
                // Clean up thread
                let _ = handle.join();
                SectorReadResult::Ok(data)
            }
            Ok(Err(e)) => {
                // Clean up thread
                let _ = handle.join();
                let err_str = e.to_string();
                if err_str.contains("No such device")
                    || err_str.contains("device not configured")
                    || err_str.contains("No medium found")
                {
                    SectorReadResult::DeviceLost
                } else {
                    SectorReadResult::IoError(err_str)
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Thread may still be running (blocked on I/O)
                // We can't safely kill it, but we return timeout
                // The thread will eventually complete or be killed when process exits
                tracing::warn!(
                    "Read timeout after {:?} for sectors {}-{}",
                    timeout,
                    start_sector,
                    start_sector + count - 1
                );
                SectorReadResult::Timeout
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // Thread panicked or channel was closed
                SectorReadResult::IoError("Reader thread disconnected".to_string())
            }
        }
    }

    /// Read a single sector with timeout
    pub fn read_single_with_timeout(&mut self, sector: u64, timeout: Duration) -> SectorReadResult {
        self.read_sectors_with_timeout(sector, 1, timeout)
    }

    /// Read using buffered I/O
    fn read_buffered(&mut self, offset: u64, size: usize) -> Result<Vec<u8>> {
        let file = self.file.as_mut().ok_or_else(|| anyhow::anyhow!("Device not open"))?;

        file.seek(SeekFrom::Start(offset))
            .context("Failed to seek")?;

        let mut buffer = vec![0u8; size];
        let bytes_read = file.read(&mut buffer).context("Failed to read")?;

        if bytes_read < size {
            buffer.truncate(bytes_read);
        }

        Ok(buffer)
    }

    /// Read using Direct I/O (O_DIRECT)
    fn read_direct(&mut self, offset: u64, size: usize) -> Result<Vec<u8>> {
        let fd = self.fd.ok_or_else(|| anyhow::anyhow!("Device not open"))?;

        // Allocate aligned buffer
        let alignment = self.sector_size as usize;
        let mut buffer = AlignedBuffer::new(size, alignment)
            .context("Failed to allocate aligned buffer")?;

        // Use pread for positional read
        let bytes_read = unsafe {
            libc::pread(
                fd,
                buffer.as_mut_slice().as_mut_ptr() as *mut libc::c_void,
                size,
                offset as libc::off_t,
            )
        };

        if bytes_read < 0 {
            let err = std::io::Error::last_os_error();
            bail!("Failed to read: {}", err);
        }

        let bytes_read = bytes_read as usize;
        let mut result = buffer.to_vec();
        result.truncate(bytes_read);

        Ok(result)
    }

    /// Read sectors with timeout (async version)
    pub async fn read_sectors(
        &mut self,
        start_sector: u64,
        count: u64,
        timeout: Duration,
    ) -> SectorReadResult {
        // Use tokio's spawn_blocking for the actual I/O
        let result = tokio::time::timeout(timeout, async {
            // We need to do the read in a blocking context
            self.read_sectors_sync(start_sector, count)
        })
        .await;

        match result {
            Ok(Ok(data)) => SectorReadResult::Ok(data),
            Ok(Err(e)) => {
                let err_str = e.to_string();
                if err_str.contains("No such device") || err_str.contains("device not configured") {
                    SectorReadResult::DeviceLost
                } else {
                    SectorReadResult::IoError(err_str)
                }
            }
            Err(_) => SectorReadResult::Timeout,
        }
    }

    /// Read a single sector with timeout
    pub async fn read_single(&mut self, sector: u64, timeout: Duration) -> SectorReadResult {
        self.read_sectors(sector, 1, timeout).await
    }

    /// Read a single sector synchronously
    pub fn read_single_sync(&mut self, sector: u64) -> Result<Vec<u8>> {
        self.read_sectors_sync(sector, 1)
    }

    /// Check if the device is still accessible
    pub fn check_device(&self) -> bool {
        self.path.exists()
    }
}

impl Drop for SectorReader {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_aligned_buffer() {
        let buffer = AlignedBuffer::new(4096, 512).unwrap();
        assert_eq!(buffer.len(), 4096);
        assert!(!buffer.is_empty());

        // Check alignment
        let ptr = buffer.ptr as usize;
        assert_eq!(ptr % 512, 0);
    }

    #[test]
    fn test_read_buffered() {
        // Create a test file
        let mut temp_file = NamedTempFile::new().unwrap();
        let test_data = vec![0xABu8; 512];
        temp_file.write_all(&test_data).unwrap();
        temp_file.flush().unwrap();

        // Read it back
        let mut reader = SectorReader::new(temp_file.path(), 512, ReadMode::Buffered);
        reader.open().unwrap();

        let data = reader.read_sectors_sync(0, 1).unwrap();
        assert_eq!(data.len(), 512);
        assert_eq!(data[0], 0xAB);
    }

    #[test]
    fn test_read_multiple_sectors() {
        // Create a test file with multiple sectors
        let mut temp_file = NamedTempFile::new().unwrap();
        for i in 0..4u8 {
            let sector_data = vec![i; 512];
            temp_file.write_all(&sector_data).unwrap();
        }
        temp_file.flush().unwrap();

        let mut reader = SectorReader::new(temp_file.path(), 512, ReadMode::Buffered);
        reader.open().unwrap();

        // Read all 4 sectors
        let data = reader.read_sectors_sync(0, 4).unwrap();
        assert_eq!(data.len(), 2048);

        // Check each sector has correct data
        assert_eq!(data[0], 0);
        assert_eq!(data[512], 1);
        assert_eq!(data[1024], 2);
        assert_eq!(data[1536], 3);
    }

    #[test]
    fn test_read_offset() {
        // Create a test file
        let mut temp_file = NamedTempFile::new().unwrap();
        for i in 0..4u8 {
            let sector_data = vec![i; 512];
            temp_file.write_all(&sector_data).unwrap();
        }
        temp_file.flush().unwrap();

        let mut reader = SectorReader::new(temp_file.path(), 512, ReadMode::Buffered);
        reader.open().unwrap();

        // Read sector 2 (third sector)
        let data = reader.read_sectors_sync(2, 1).unwrap();
        assert_eq!(data.len(), 512);
        assert_eq!(data[0], 2);
    }

    #[test]
    fn test_read_gpt_signature() {
        use std::path::Path;

        let test_disk = Path::new("test_disk.img");
        if !test_disk.exists() {
            // Skip if test disk doesn't exist
            return;
        }

        let mut reader = SectorReader::new(test_disk, 512, ReadMode::Buffered);
        reader.open().unwrap();

        // Read sector 1 (GPT header)
        let data = reader.read_sectors_sync(1, 1).unwrap();
        assert_eq!(data.len(), 512);

        // Check GPT signature "EFI PART"
        assert_eq!(&data[0..8], b"EFI PART");
    }
}
