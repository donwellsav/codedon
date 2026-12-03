#!/usr/bin/env bash
# Verify a signed/notarized macOS DMG (phase B7 gate G-B7-4/6).
#
# Mounts the DMG read-only, copies the app out, and checks the signature chain, the notarization
# ticket and the universal slices — the three things a downloaded DMG must prove. This script does
# not run the GUI app; the launch proof is the Windows CI smoke plus the real-hardware checklist in
# docs/RELEASE.md.
set -euo pipefail

DMG="${1:?usage: verify-dmg.sh <path-to.dmg>}"
MOUNT_POINT=$(mktemp -d)
WORK=$(mktemp -d)
cleanup() {
  hdiutil detach "$MOUNT_POINT" -quiet 2>/dev/null || true
  rm -rf "$MOUNT_POINT" "$WORK"
}
trap cleanup EXIT

echo "==> mounting $DMG"
hdiutil attach "$DMG" -nobrowse -readonly -mountpoint "$MOUNT_POINT" -quiet

APP=$(find "$MOUNT_POINT" -maxdepth 1 -name "*.app" | head -1)
if [ -z "$APP" ]; then
  echo "DMG PROOF FAILED: the disk image contains no .app bundle" >&2
  exit 1
fi
cp -R "$APP" "$WORK/"
COPIED_APP="$WORK/$(basename "$APP")"

echo "==> stapler validate (notarization ticket)"
if ! xcrun stapler validate -v "$COPIED_APP"; then
  echo "DMG PROOF FAILED: the app has no stapled notarization ticket" >&2
  exit 1
fi

echo "==> codesign --verify --deep --strict"
codesign --verify --deep --strict --verbose=2 "$COPIED_APP"

echo "==> spctl assessment"
spctl -a -vv "$COPIED_APP"

echo "==> universal slices"
lipo -info "$COPIED_APP/Contents/MacOS/codedon"
SIDECARS=("codedond" "codedon-mcp" "codedon-terminald" "codedon-terminal" "codedon-crashmon")
for sidecar in "${SIDECARS[@]}"; do
  if [ ! -f "$COPIED_APP/Contents/MacOS/$sidecar" ]; then
    echo "DMG PROOF FAILED: the app bundle is missing $sidecar" >&2
    exit 1
  fi
  codesign --verify --strict "$COPIED_APP/Contents/MacOS/$sidecar"
done
echo "==> DMG proof passed ($(basename "$DMG"))"
