#!/bin/bash
# Setup a dm-flakey device for testing disk-rescue with read errors
#
# dm-flakey creates a device that:
# - Works normally for "up_interval" I/O operations
# - Then fails for "down_interval" I/O operations
# - Repeats this cycle

set -e

IMG_FILE="${1:-test_disk.img}"
LOOP_DEV=""
FLAKEY_NAME="flakey_test"

# Configuration
UP_INTERVAL=20    # Number of successful I/Os before failure
DOWN_INTERVAL=5   # Number of failed I/Os

cleanup() {
    echo "Cleaning up..."
    sudo dmsetup remove "$FLAKEY_NAME" 2>/dev/null || true
    if [ -n "$LOOP_DEV" ]; then
        sudo losetup -d "$LOOP_DEV" 2>/dev/null || true
    fi
}

trap cleanup EXIT

if [ ! -f "$IMG_FILE" ]; then
    echo "Error: Image file '$IMG_FILE' not found"
    exit 1
fi

echo "=== Setting up dm-flakey test device ==="
echo "Image file: $IMG_FILE"
echo "Up interval: $UP_INTERVAL I/Os"
echo "Down interval: $DOWN_INTERVAL I/Os"
echo ""

# Create loop device
echo "Creating loop device..."
LOOP_DEV=$(sudo losetup --find --show "$IMG_FILE")
echo "Loop device: $LOOP_DEV"

# Get size in sectors (512-byte sectors for dm)
SIZE_SECTORS=$(sudo blockdev --getsz "$LOOP_DEV")
echo "Size: $SIZE_SECTORS sectors"

# Create dm-flakey device
# Table format: start length flakey <dev> <offset> <up_interval> <down_interval> [<num_features> [<feature>...]]
echo "Creating dm-flakey device..."
sudo dmsetup create "$FLAKEY_NAME" --table "0 $SIZE_SECTORS flakey $LOOP_DEV 0 $UP_INTERVAL $DOWN_INTERVAL"

echo ""
echo "=== dm-flakey device created ==="
echo "Device: /dev/mapper/$FLAKEY_NAME"
echo ""
echo "The device will:"
echo "  - Allow $UP_INTERVAL successful I/O operations"
echo "  - Then fail the next $DOWN_INTERVAL I/O operations"
echo "  - Repeat this cycle"
echo ""
echo "To test with disk-rescue:"
echo "  disk-rescue init -d /dev/mapper/$FLAKEY_NAME -o recovery_flakey"
echo "  cd recovery_flakey && disk-rescue run"
echo ""
echo "To cleanup when done:"
echo "  sudo dmsetup remove $FLAKEY_NAME"
echo "  sudo losetup -d $LOOP_DEV"
echo ""
echo "Press Enter to keep the device running, or Ctrl+C to cleanup now..."
read

# Keep running until interrupted
echo "Device is active. Press Ctrl+C to cleanup..."
while true; do
    sleep 1
done
