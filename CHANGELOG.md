# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Add incremental updates to the 2D chunk map display during recovery, significantly improving the performance and responsiveness of the map by only redrawing cells that have changed. This enhancement provides users with a more efficient real-time visual feedback experience during recovery operations.
- Add live 2D chunk map display during recovery with the `--map` option in the `run` command, providing real-time visual feedback on recovery progress and chunk status.
- Add 2D chunk map visualization to the `status` command, allowing users to view a graphical representation of chunk recovery status, enhancing the ability to quickly assess recovery progress and identify damaged regions.
- Show counts of partial and failed chunks in the progress bar, providing users with more detailed feedback on the recovery process status.
- Add speed statistics to the progress bar, displaying chunks per second, sectors per second, and data transfer rate in MB/s, enhancing user feedback during recovery operations.
- Chunk subdirectory organization to limit the number of files per directory, improving file management and access performance.
- Gap detection and handling for non-contiguous recovery, including strategies to fill gaps with a fill byte or output specific regions.
- Command-line options for gap handling in the `concat` command, allowing users to specify `--fill-gaps` to fill gaps or `--region` to output only a specific region when gaps exist.
- User confirmation prompt for partial disk recovery operations, with a `--force` option to bypass the prompt.
- Partition table detection for **MBR** and **GPT** with recovery-safe reading, allowing users to list and recover specific partitions by index.
- Sector range support for partial disk recovery, allowing users to specify a start and end sector for targeted recovery operations.
- Read speed throttling to minimize stress on failing drives, including sector and chunk delays, maximum read speed limits, and adaptive throttling that adjusts based on error rates.
- Multi-pass recovery with configurable strategies (Quick Scan, Thorough, Aggressive, Final Verification)
- USB power cycling integration via `uhubctl` for recovering stuck devices
- Consistency checking with multiple reads per sector and confidence scoring
- Variant storage for sectors with inconsistent reads
- Read timeouts with configurable duration
- Session-local `config.toml` created on init, auto-loaded by all commands
- Chunk access commands: `concat`, `stream`, `mount` (FUSE)
- Forensic logging with detailed JSON Lines event tracking
- HTML reports with sector heatmap visualization
- Direct I/O support (O_DIRECT) for bypassing kernel buffer cache
- Device info detection for better hardware compatibility
- Gitea Actions workflows for CI, releases, and auto-changelog

### Changed
- Improve performance and spacing of the 2D chunk map display during recovery, enhancing the visual feedback and responsiveness of the map.
- Refactor `run.rs` into a modular chunk processing structure, enhancing the maintainability and flexibility of the recovery process.
- Change the log level of improved chunk processing details from **info** to **debug**, reducing verbosity for standard operation logs.
- Refactor `main.rs` into a modular CLI and command structure, enhancing maintainability and scalability of the codebase.
- Update the `info` command to use the device from the session directory if no `--device` is specified, enhancing usability by reducing the need for redundant command-line arguments.
- Update the `partitions` command to use the device from the session directory if no `--device` is specified, improving usability by reducing the need for redundant command-line arguments.
- All session commands accept optional directory argument for easier workflow

### Fixed
- Sector positioning: fill bytes now placed at exact failed sector positions, not appended
- Partial chunk handling with correct padding to expected size

---

[Unreleased]: https://git.apps.pcbastler.de/things/disk-rescue/compare/v0.1.0...HEAD
