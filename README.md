# Disk Rescue

**Sector-based data recovery tool for failing storage devices**

[![Build](https://git.apps.pcbastler.de/things/disk-rescue/actions/workflows/ci.yml/badge.svg)](https://git.apps.pcbastler.de/things/disk-rescue/actions)
[![License: Proprietary](https://img.shields.io/badge/License-Proprietary-red.svg)](LICENSE)

Disk Rescue is a specialized tool for recovering data from storage devices with failing controllers. It uses a multi-pass approach with USB power-cycling to handle devices that hang or crash during read operations.

## Features

- **Multi-pass recovery** - Four passes with progressively smaller batch sizes
- **USB power-cycling** - Automatic power cycling via `uhubctl` for stuck controllers
- **Consistency checking** - Multiple reads per sector with confidence scoring
- **Variant storage** - Conflicting reads saved for manual analysis
- **Read timeouts** - Configurable timeouts prevent hanging on bad sectors
- **Session-local config** - Each recovery session has its own `config.toml`
- **Forensic logging** - Every operation logged in JSON Lines format
- **HTML reports** - Visual heatmap of disk health and recovery progress
- **Flexible output** - `concat`, `stream`, or FUSE `mount` recovered data
- **Direct I/O** - Bypass kernel cache for more reliable reads

## Use Case

This tool was developed for recovering data from a NVMe SSD with a failing controller. The controller would crash after reading a variable number of sectors, requiring a full power cycle to recover.

Traditional tools like `ddrescue` could not handle this scenario effectively because they don't support USB power-cycling between read attempts.

## Requirements

- Linux (tested on Ubuntu 24.04)
- Rust 1.74+ (for building)
- `uhubctl` (for USB power control, optional)
- USB hub with per-port power switching (for power cycling)
- USB enclosure for the failing drive

## Installation

```bash
# Install uhubctl (optional, for power cycling)
sudo apt install uhubctl

# Check if your USB hub supports power switching
sudo uhubctl

# Build disk-rescue
cargo build --release

# Build with FUSE mount support (optional)
cargo build --release --features fuse

# Install (optional)
cargo install --path .
```

## Quick Start

```bash
# 1. Initialize recovery session
sudo disk-rescue init \
    --device /dev/sdb \
    --output /mnt/recovery/mydisk

# 2. Start recovery (from recovery directory)
cd /mnt/recovery/mydisk
sudo disk-rescue run

# 3. Check progress
sudo disk-rescue status

# 4. Generate report
sudo disk-rescue report

# 5. Create final image (choose one)
sudo disk-rescue concat -o mydisk.raw        # Fast concatenation
sudo disk-rescue stream | gzip > mydisk.gz   # Stream to compression
sudo disk-rescue finalize -o mydisk.raw      # With verification
```

### With USB Power Cycling

```bash
# Find your USB hub
sudo uhubctl

# Initialize with power cycling
sudo disk-rescue init \
    --device /dev/sdb \
    --output /mnt/recovery/mydisk \
    --usb-hub 2-1 \
    --usb-port 2

# Run - power cycling happens automatically on errors
sudo disk-rescue run
```

## Commands

| Command | Description |
|---------|-------------|
| `init` | Initialize new recovery session |
| `run` | Start or resume recovery |
| `status` | Show progress and statistics |
| `verify` | Verify chunk integrity |
| `concat` | Concatenate chunks to raw image |
| `stream` | Stream chunks to stdout |
| `mount` | FUSE mount as virtual disk (requires `--features fuse`) |
| `finalize` | Create final image with verification |
| `report` | Generate HTML/JSON/text report |
| `info` | Show device information |
| `partitions` | List partitions on a device |

### Chunk Access Examples

```bash
# Fast raw image creation
disk-rescue concat -o image.raw

# Compressed backup
disk-rescue stream | zstd -T0 > image.raw.zst

# Network transfer
disk-rescue stream | ssh remote "cat > /backup/image.raw"

# Mount for analysis (requires FUSE feature)
disk-rescue mount -m /mnt/recovery
testdisk /mnt/recovery/disk.img
fusermount -u /mnt/recovery
```

## Configuration

After `init`, a `config.toml` is created in your recovery directory. Edit it to adjust settings between passes:

```toml
[device]
path = "/dev/sdb"
sector_size = 512
read_mode = "direct"  # direct, buffered, direct_sync

[output]
directory = "/mnt/recovery/mydisk"
sectors_per_chunk = 200000
bad_sector_fill = 0  # Byte to fill unreadable sectors

[power]
enabled = true
usb_hub = "2-1"
usb_port = 2
power_off_ms = 2000
power_on_wait_ms = 1000

[timing]
read_timeout_ms = 10000

[recovery]
max_chunk_retries = 5
consistency_reads = 3
consistency_threshold = 0.66
save_variants = true
```

See `config.example.toml` for full documentation of all options.

## Recovery Passes

| Pass | Name | Batch Size | Strategy |
|------|------|------------|----------|
| 1 | Quick Scan | 10,000 sectors | Fast coverage, skip on error |
| 2 | Retry Failed | 1,000 sectors | Retry failed chunks, reverse direction |
| 3 | Aggressive | 100 sectors | Alternating direction, smaller batches |
| 4 | Final Verification | 100 sectors | Consistency checking, 3 reads each |

### Power Cycling

When a read timeout or I/O error is detected:

1. Power off USB port via `uhubctl`
2. Wait for capacitor discharge (2+ seconds)
3. Power on USB port
4. Wait for device to re-enumerate
5. Resume recovery

### Data Integrity

- **Consistency checking**: Each sector read multiple times in Pass 4
- **Variant storage**: Conflicting reads saved in `variants/` directory
- **Confidence scoring**: Sectors with < 66% agreement flagged as uncertain
- **SHA256 checksums**: For each completed chunk
- **Forensic logging**: All operations logged with timestamps

## Output Structure

```
recovery_dir/
├── config.toml           # Session configuration (editable)
├── state.json            # Recovery state (for resume)
├── pass_history.json     # History of all passes
├── chunks/               # Chunk data files (.bin)
├── meta/                 # Chunk metadata (.json)
├── variants/             # Conflicting sector reads
│   ├── index.json
│   └── data/
├── logs/
│   └── forensic.jsonl    # Machine-readable forensic log
└── reports/
    └── report_*.html     # Visual reports with heatmap
```

## Safety Notes

- **Never run on your source disk directly** - Always use a USB enclosure
- **Have enough free space** - You need at least as much space as the source disk
- **Use a dedicated system** - Recovery can take days and will stress the USB subsystem
- **Monitor temperatures** - Failing drives can overheat
- **Keep power stable** - Use a UPS if possible

## Troubleshooting

### Device not found after power cycle

Increase `power_on_wait_ms` in config.toml. Some enclosures need more time to re-enumerate.

### Reads always timeout

Try `read_mode = "buffered"` instead of `"direct"`. Some USB enclosures don't handle O_DIRECT well.

### uhubctl can't control my hub

Not all USB hubs support per-port power switching. Check `sudo uhubctl` output. If your hub isn't listed, you need a different hub or can run without power cycling.

## Building from Source

```bash
# Standard build
cargo build --release

# With FUSE support
cargo build --release --features fuse

# Run tests
cargo test

# Run with verbose logging
RUST_LOG=debug cargo run -- status
```

## Development

This project was developed with AI assistance.

## Disclaimer

This software is provided "as is", without warranty of any kind. Use at your own risk. Repeated read attempts and power cycling may cause further damage to already failing hardware, potentially rendering the device completely unusable. The author assumes no liability for data loss, hardware damage, or any other damages resulting from the use of this tool.

## License

Proprietary - See [LICENSE](LICENSE) file for details.

