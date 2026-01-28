# Disk Rescue

**Sector-based data recovery tool for failing storage devices**

Disk Rescue is a specialized tool for recovering data from storage devices with failing controllers. It uses a multi-pass approach with USB power-cycling to handle devices that hang or crash during read operations.

## Features

- **Multi-pass recovery** - Progressively decreasing batch sizes to maximize recovery
- **USB power-cycling** - Automatic power cycling via `uhubctl` for stuck controllers
- **Comprehensive forensic logging** - Every operation logged for post-mortem analysis
- **HTML reports with heatmap** - Visual representation of disk health and recovery progress
- **Configurable read modes** - Direct I/O, buffered, or paranoid mode
- **Chunk-based storage** - Resumable, crash-safe recovery process
- **Universal device support** - NVMe, SATA SSD, HDD via USB enclosure

## Use Case

This tool was developed for recovering data from a NVMe SSD with a failing controller. The controller would crash after reading a variable number of sectors, requiring a full power cycle to recover.

Traditional tools like `ddrescue` could not handle this scenario effectively because they don't support USB power-cycling between read attempts.

## Requirements

- Linux (tested on Ubuntu 24.04)
- Rust 1.70+ (for building)
- `uhubctl` (for USB power control)
- USB hub with per-port power switching
- USB enclosure for the failing drive

## Installation

```bash
# Install uhubctl
sudo apt install uhubctl

# Check if your USB hub supports power switching
sudo uhubctl

# Build disk-rescue
cargo build --release

# Install (optional)
cargo install --path .
```

## Quick Start

```bash
# 1. Check your USB setup
sudo uhubctl

# 2. Initialize recovery session
sudo disk-rescue init \
    --device /dev/sdb \
    --output /mnt/recovery/mydisk \
    --usb-hub 2-1 \
    --usb-port 2

# 3. Start recovery
sudo disk-rescue run

# 4. Check progress (in another terminal)
sudo disk-rescue status

# 5. Generate report
sudo disk-rescue report

# 6. Create final image
sudo disk-rescue finalize --output /mnt/recovery/mydisk.raw
```

## Configuration

Copy `config.example.toml` to `config.toml` and adjust for your setup:

```toml
[device]
path = "/dev/sdb"
read_mode = "direct"

[output]
directory = "/mnt/recovery/mydisk"
sectors_per_chunk = 200_000

[power]
enabled = true
usb_hub = "2-1"
usb_port = 2
```

See `config.example.toml` for full documentation of all options.

## How It Works

### Recovery Passes

1. **Fast Scan** - Large batches (10,000 sectors), quick coverage
2. **Medium Retry** - Medium batches (1,000 sectors), retry failures
3. **Fine Recovery** - Small batches (100 sectors), reverse direction
4. **Sector-by-Sector** - Individual sectors with consistency verification

### Power Cycling

When a read timeout or error is detected:

1. Power off USB port via `uhubctl`
2. Wait for capacitor discharge (2+ seconds)
3. Power on USB port
4. Wait for device to enumerate
5. Resume from where we left off

### Data Integrity

- Each sector can be read multiple times for verification
- Conflicting reads are saved as variants for later analysis
- SHA256 checksums for each chunk
- CRC32 for quick sector verification
- All operations logged with timestamps

## Output Structure

```
output_dir/
├── state.json              # Recovery state (for resume)
├── chunks/                 # Chunk data files
├── meta/                   # Chunk metadata
├── variants/               # Conflicting sector reads
├── logs/
│   ├── recovery.log        # Human-readable log
│   └── forensic.jsonl      # Machine-readable forensic log
├── reports/
│   └── report.html         # Visual report with heatmap
├── bad_sectors.txt         # List of unreadable sectors
└── final/
    └── image.raw           # Final disk image
```

## Safety Notes

- **Never run on your source disk directly** - Always use a USB enclosure
- **Have enough free space** - You need at least as much space as the source disk
- **Use a dedicated system** - Recovery can take days and will stress the USB subsystem
- **Monitor temperatures** - Failing drives can overheat

## License

Proprietary - See LICENSE file for details.

## Contributing

Contributions welcome! Please see PLAN.md for architecture and implementation details.
