//! Read mode implementations

pub use crate::config::ReadMode;

impl ReadMode {
    /// Get the file open flags for this read mode
    pub fn open_flags(&self) -> i32 {
        match self {
            ReadMode::Direct => libc::O_RDONLY | libc::O_DIRECT,
            ReadMode::Buffered => libc::O_RDONLY,
            ReadMode::DirectSync => libc::O_RDONLY | libc::O_DIRECT | libc::O_SYNC,
        }
    }

    /// Description of this read mode
    pub fn description(&self) -> &'static str {
        match self {
            ReadMode::Direct => "Direct I/O (O_DIRECT) - bypasses kernel cache",
            ReadMode::Buffered => "Buffered I/O - uses kernel cache",
            ReadMode::DirectSync => "Direct + Sync I/O (O_DIRECT | O_SYNC) - paranoid mode",
        }
    }
}
