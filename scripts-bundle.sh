#!/bin/bash
# Build a macOS .app bundle (ad-hoc signed) from the release binary. Usage: ./scripts-bundle.sh [outdir]
set -euo pipefail
cd "$(dirname "$0")"
OUT="${1:-dist}"; APP="$OUT/Patch Parliament.app"
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -c "import sys,json;print(next(p['version'] for p in json.load(sys.stdin)['packages'] if p['name']=='pp-app'))")
# Always build into this repo's own target dir: a CARGO_TARGET_DIR left in the shell would build elsewhere and the next line would bundle a STALE binary.
unset CARGO_TARGET_DIR
cargo build -q --release -p pp-app
rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/pp-app "$APP/Contents/MacOS/pp-app"
# icon: generated, no external assets
python3 - "$OUT" <<'PY'
import sys, os, subprocess
from PIL import Image, ImageDraw
out = sys.argv[1]; iset = os.path.join(out, "pp.iconset"); os.makedirs(iset, exist_ok=True)
def draw(n):
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    d.rounded_rectangle([n*.06, n*.06, n*.94, n*.94], radius=n*.2, fill=(32, 38, 56, 255))
    for i in range(5):  # parliament arc: dots on a semicircle
        import math
        a = math.pi * (0.1 + 0.8 * i / 4)
        cx, cy = n*.5 + math.cos(a + math.pi) * n*.27, n*.62 + math.sin(a + math.pi) * n*.27
        r = n*.06; d.ellipse([cx-r, cy-r, cx+r, cy+r], fill=(120, 200, 160, 255))
    d.rounded_rectangle([n*.3, n*.68, n*.7, n*.74], radius=n*.03, fill=(120, 200, 160, 255))
    return im
for s in (16, 32, 128, 256, 512):
    draw(s).save(f"{iset}/icon_{s}x{s}.png"); draw(s*2).save(f"{iset}/icon_{s}x{s}@2x.png")
subprocess.check_call(["iconutil", "-c", "icns", iset, "-o", f"{out}/pp.icns"])
PY
cp "$OUT/pp.icns" "$APP/Contents/Resources/pp.icns"; rm -rf "$OUT/pp.iconset" "$OUT/pp.icns"
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Patch Parliament</string>
<key>CFBundleDisplayName</key><string>Patch Parliament</string>
<key>CFBundleIdentifier</key><string>com.patchparliament.app</string>
<key>CFBundleExecutable</key><string>pp-app</string>
<key>CFBundleIconFile</key><string>pp</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PL
plutil -lint "$APP/Contents/Info.plist"
codesign --force --deep --sign - "$APP" 2>&1
codesign --verify --deep --strict "$APP" && echo "codesign: valid (ad-hoc)"
echo "built: $APP"
