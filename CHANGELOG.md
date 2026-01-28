# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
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
- Sector positioning bugfix: fill bytes now placed at exact failed sector positions
- All session commands accept optional directory argument for easier workflow

### Fixed
- Sectors that fail during fallback reads are now filled at their correct byte offset

---

[Unreleased]: https://git.apps.pcbastler.de/things/disk-rescue/compare/v0.1.0...HEAD
