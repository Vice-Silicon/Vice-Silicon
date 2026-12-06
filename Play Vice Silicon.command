#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
CONFIG_DIR="$HOME/Library/Application Support/ViceSilicon"
CONFIG_FILE="$CONFIG_DIR/config.env"
mkdir -p "$CONFIG_DIR"

clear
echo "=================================================="
echo "        Vice Silicon - Direct Metal Launcher      "
echo "=================================================="
echo ""

TOTAL_RAM_GB=$(( $(sysctl -n hw.memsize) / 1024 / 1024 / 1024 ))
CHIP_NAME=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || echo "Apple Silicon")
echo "System: $CHIP_NAME ($TOTAL_RAM_GB GB Unified Memory)"

GAME_EXE=""
if [ -f "$CONFIG_FILE" ]; then
    # shellcheck disable=SC1090
    source "$CONFIG_FILE"
fi

if [ -z "$GAME_EXE" ] || [ ! -e "$GAME_EXE" ]; then
    echo ""
    echo "First-time setup: Drag your game .exe into this window and press Enter:"
    read -r INPUT_PATH
    GAME_EXE=$(echo "$INPUT_PATH" | sed -e "s/^['\"]//" -e "s/['\"]$//" -e 's/\\ / /g' | xargs)
    if [ -z "$GAME_EXE" ] || [ ! -e "$GAME_EXE" ]; then
        echo "Invalid or missing executable path. Exiting."
        read -r -p "Press Enter to close..."
        exit 1
    fi
    printf 'GAME_EXE=%q\n' "$GAME_EXE" > "$CONFIG_FILE"
    echo "Saved path to $CONFIG_FILE"
fi

if [ "$TOTAL_RAM_GB" -le 18 ]; then
    DEFAULT_SET="16gb"
    DEFAULT_SCALE="0.50"
    DEFAULT_LABEL="16 GB Mac Optimized (540p -> 1080p MetalFX, Series S)"
else
    DEFAULT_SET="fps30"
    DEFAULT_SCALE="0.67"
    DEFAULT_LABEL="24 GB+ Mac Balanced (720p -> 1080p MetalFX, Series S)"
fi

echo ""
echo "Select launch option:"
echo "  1) Recommended:  $DEFAULT_LABEL"
echo "  2) 16 GB Safe:   540p -> 1080p MetalFX (Lowest RAM & GPU load)"
echo "  3) 30 FPS Push:  Async queue set + 540p -> 1080p MetalFX"
echo "  4) Change saved game .exe path"
echo ""
read -r -p "Choice [1-4, default 1]: " CHOICE

case "${CHOICE:-1}" in
    2) VSET="16gb"; RENDER_SCALE="0.50" ;;
    3) VSET="fps30"; RENDER_SCALE="0.50" ;;
    4)
        rm -f "$CONFIG_FILE"
        exec "$0"
        ;;
    *) VSET="$DEFAULT_SET"; RENDER_SCALE="$DEFAULT_SCALE" ;;
esac

VICTORY_SH="$SCRIPT_DIR/tools/macos/victory.sh"
if [ ! -f "$VICTORY_SH" ]; then
    echo "ERROR: Missing $VICTORY_SH"
    read -r -p "Press Enter to close..."
    exit 1
fi

echo ""
echo "Starting Vice Silicon (Set: $VSET | Scale: ${RENDER_SCALE}x -> 1080p MetalFX)..."
echo "--------------------------------------------------"

exec env \
    VICTORY_SET="$VSET" \
    VICTORY_D3D12_PROFILE=0 \
    VICTORY_BVH_BUILDER=0 \
    VICTORY_RAY_SKIP="activate,shadow" \
    VICTORY_SYNC_EARLY=1 \
    VICTORY_PREP_AHEAD="ranges" \
    VICTORY_ALIAS_MAPPED=1 \
    VICTORY_GPU_TITLE_COPIES=1 \
    VICTORY_EVICT_HEAP_UAV=1 \
    VICTORY_SPILL_SHADERS=1 \
    VICTORY_RENDER_SCALE="$RENDER_SCALE" \
    "$VICTORY_SH" run --console series-s --execute "$GAME_EXE"
