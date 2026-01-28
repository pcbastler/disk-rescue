# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Auto-changelog** workflow for automatic changelog updates
- **Gitea Actions** workflows for continuous integration and release management
- **Finalize** command to complete recovery sessions
- **HTML report generation** with sector heatmap visualization
- **Status** command and resume functionality for interrupted recoveries
- **Chunk verification** command to ensure data integrity
- **Multi-Pass Recovery** with configurable strategies for enhanced data recovery
- **Forensic logging** integrated into recovery runs for detailed event tracking
- **Chunk access** features including `concat`, `stream`, and `mount` (FUSE)
- **Device info detection** for better hardware compatibility
- Multi-pass recovery with configurable pass strategies (Quick Scan, Thorough, Aggressive, Final Verification)
- USB power cycling integration via uhubctl for recovering stuck devices
- Consistency checking with multiple reads per sector and confidence scoring
- Variant storage for sectors with inconsistent reads
- Read timeouts with configurable duration
- Session-local config.toml created on init, auto-loaded by all commands
- Chunk access commands: `concat`, `stream`, `mount` (FUSE)
- Forensic logging with detailed event tracking
- HTML reports with sector heatmap visualization
- Direct I/O support (O_DIRECT) for bypassing kernel buffer cache

### Changed
- **Sector positioning** improvements to handle partial failures more accurately
- Sector positioning bugfix: fill bytes now placed at exact failed sector positions
- All session commands accept optional directory argument for easier workflow

### Fixed
- **Partial chunk handling** bugs that could lead to data inconsistency
- **Chunk size consistency** by padding incomplete chunks with fill bytes
- Sectors that fail during fallback reads are now filled at their correct byte offset

---

[Unreleased]: https://git.apps.pcbastler.de/things/disk-rescue/compare/v0.1.0...HEAD
