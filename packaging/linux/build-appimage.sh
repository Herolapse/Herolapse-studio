#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 ]]; then
    echo "Usage: $0 <binary_path> <output_appimage> [ffmpeg_bin_path]" >&2
    exit 1
fi

BINARY_PATH="$1"
OUTPUT_APPIMAGE="$2"
FFMPEG_BIN="${3:-}"

if [[ ! -f "$BINARY_PATH" ]]; then
    echo "Error: binary not found at '$BINARY_PATH'" >&2
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
APPDIR="$(mktemp -d)"
trap 'rm -rf "$APPDIR"' EXIT

mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/scalable/apps"

cp "$BINARY_PATH" "$APPDIR/usr/bin/herolapse-studio"
chmod +x "$APPDIR/usr/bin/herolapse-studio"

if [[ -n "$FFMPEG_BIN" && -f "$FFMPEG_BIN" ]]; then
    cp "$FFMPEG_BIN" "$APPDIR/usr/bin/ffmpeg"
    chmod +x "$APPDIR/usr/bin/ffmpeg"
fi

cp "$SCRIPT_DIR/herolapse-studio.desktop" "$APPDIR/herolapse-studio.desktop"
cp "$SCRIPT_DIR/herolapse-studio.desktop" "$APPDIR/usr/share/applications/herolapse-studio.desktop"

if [[ -f "$REPO_ROOT/assets/herolapse-logo.svg" ]]; then
    cp "$REPO_ROOT/assets/herolapse-logo.svg" "$APPDIR/herolapse-studio.svg"
    cp "$REPO_ROOT/assets/herolapse-logo.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/herolapse-studio.svg"
fi

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export PATH="${HERE}/usr/bin:${PATH}"
exec "${HERE}/usr/bin/herolapse-studio" "$@"
EOF
chmod +x "$APPDIR/AppRun"

APPIMAGETOOL="${APPIMAGETOOL:-appimagetool}"
mkdir -p "$(dirname "$OUTPUT_APPIMAGE")"
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$APPIMAGETOOL" "$APPDIR" "$OUTPUT_APPIMAGE"
chmod +x "$OUTPUT_APPIMAGE"
