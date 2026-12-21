#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

source "$REPO_ROOT/scripts/env.sh"

VERSION="0.1.1"
PKG_NAME="Quarkoad-v${VERSION}-windows-x64"
OUT_ZIP="$REPO_ROOT/dist/${PKG_NAME}-portable.zip"
SKIP_BUILD=0
if [[ "${1:-}" == "--skip-build" ]]; then
  SKIP_BUILD=1
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "=== Building Windows x86_64 release binary via cargo-xwin ==="
  pnpm --dir apps/desktop tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --no-bundle
fi

EXE_PATH="$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/release/quarkoad.exe"
if [[ ! -f "$EXE_PATH" ]]; then
  echo "ERROR: missing $EXE_PATH" >&2
  exit 1
fi

echo "=== Verifying quarkoad.exe PE32+ header and < 15 MiB core size budget ==="
/usr/bin/python3 - "$EXE_PATH" <<'PY'
import pathlib, struct, sys
p = pathlib.Path(sys.argv[1])
b = p.read_bytes()
assert len(b) < 15 * 1024 * 1024, f"quarkoad.exe exceeds 15 MiB target: {len(b)} bytes"
assert b[:2] == b"MZ", "Missing MZ header"
pe_off = struct.unpack_from("<I", b, 0x3C)[0]
assert b[pe_off:pe_off+4] == b"PE\x00\x00", "Missing PE signature"
machine = struct.unpack_from("<H", b, pe_off + 4)[0]
opt_magic = struct.unpack_from("<H", b, pe_off + 24)[0]
assert machine == 0x8664 and opt_magic == 0x020B, f"Unexpected PE target: machine=0x{machine:04x}, opt=0x{opt_magic:04x}"
print(f"OK quarkoad.exe: {len(b)} bytes ({len(b)/1024/1024:.2f} MiB), PE32+ x86_64")
PY

MPV_DIR="$BUILD_ROOT/mpv-lgpl"
mkdir -p "$MPV_DIR"
ARCHIVE="$(find "$MPV_DIR" -maxdepth 1 -name 'mpv-dev-lgpl-x86_64-*.7z' ! -name '*-v3-*' | sort | tail -n 1 || true)"

if [[ -z "$ARCHIVE" ]]; then
  echo "=== Downloading latest non-v3 LGPL mpv-winbuild archive ==="
  DL_INFO="$(/usr/bin/python3 - <<'PY'
import json, re, sys, urllib.request
url = "https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest"
def fetch(proxy=False):
    handlers = [urllib.request.ProxyHandler({"https": "http://127.0.0.1:10808", "http": "http://127.0.0.1:10808"})] if proxy else []
    opener = urllib.request.build_opener(*handlers)
    req = urllib.request.Request(url, headers={"User-Agent": "Quarkoad-Packager/0.1"})
    with opener.open(req, timeout=20) as r:
        return json.load(r)
try:
    data = fetch(False)
except Exception:
    data = fetch(True)
pat = re.compile(r"^mpv-dev-lgpl-x86_64-[0-9].*\.7z$")
matches = [a for a in data["assets"] if pat.match(a["name"])]
if not matches:
    raise SystemExit("No non-v3 LGPL x86_64 asset found")
print(matches[0]["name"])
print(matches[0]["browser_download_url"])
PY
)"
  ASSET_NAME="$(echo "$DL_INFO" | sed -n '1p')"
  ASSET_URL="$(echo "$DL_INFO" | sed -n '2p')"
  ARCHIVE="$MPV_DIR/$ASSET_NAME"
  curl -fsSL --connect-timeout 10 --max-time 180 "$ASSET_URL" -o "$ARCHIVE" \
    || curl -fsSL --proxy http://127.0.0.1:10808 --connect-timeout 10 --max-time 180 "$ASSET_URL" -o "$ARCHIVE"
fi

STAGE_ROOT="$BUILD_ROOT/tmp/portable-pkg"
STAGE_DIR="$STAGE_ROOT/$PKG_NAME"
rm -rf "$STAGE_ROOT"
mkdir -p "$STAGE_DIR" "$REPO_ROOT/dist"

echo "=== Extracting LGPL libmpv-2.dll from $(basename "$ARCHIVE") ==="
/usr/bin/7z e -y -o"$STAGE_DIR" "$ARCHIVE" libmpv-2.dll >/dev/null

/usr/bin/python3 - "$STAGE_DIR/libmpv-2.dll" <<'PY'
import pathlib, struct, sys
p = pathlib.Path(sys.argv[1])
b = p.read_bytes()
assert b[:2] == b"MZ", "Missing MZ header"
pe_off = struct.unpack_from("<I", b, 0x3C)[0]
assert b[pe_off:pe_off+4] == b"PE\x00\x00", "Missing PE signature"
machine = struct.unpack_from("<H", b, pe_off + 4)[0]
chars = struct.unpack_from("<H", b, pe_off + 22)[0]
opt_magic = struct.unpack_from("<H", b, pe_off + 24)[0]
assert machine == 0x8664 and opt_magic == 0x020B and (chars & 0x2000) != 0, "Invalid PE32+ DLL"
print(f"OK libmpv-2.dll: {len(b)} bytes ({len(b)/1024/1024:.2f} MiB), PE32+ x86_64 DLL")
PY

cp "$EXE_PATH" "$STAGE_DIR/quarkoad.exe"
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$STAGE_DIR/THIRD_PARTY_NOTICES.md"
cp "$REPO_ROOT/README.md" "$STAGE_DIR/README.md"
cp "$REPO_ROOT/LICENSE-MIT" "$STAGE_DIR/LICENSE-MIT"
cp "$REPO_ROOT/LICENSE-APACHE" "$STAGE_DIR/LICENSE-APACHE"
cp "$REPO_ROOT/scripts/fetch-libmpv-lgpl.ps1" "$STAGE_DIR/fetch-libmpv-lgpl.ps1"

rm -f "$OUT_ZIP"
echo "=== Creating $OUT_ZIP ==="
(cd "$STAGE_ROOT" && /usr/bin/7z a -tzip -mx=5 "$OUT_ZIP" "$PKG_NAME" >/dev/null)
rm -rf "$STAGE_ROOT"

echo "=== Portable package ready ==="
ls -lh "$OUT_ZIP"
unzip -l "$OUT_ZIP"
