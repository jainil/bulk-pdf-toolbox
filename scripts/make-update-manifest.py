#!/usr/bin/env python3
"""Collect the CI build artifacts into release assets plus the updater's latest.json.

Usage: make-update-manifest.py <downloaded-artifacts-dir> <out-dir>
Env:   TAG (e.g. v0.2.0), REPO (owner/name)

Assets are renamed without spaces because GitHub replaces spaces in asset
names with dots, which would break the URLs in latest.json.
"""

import json
import os
import shutil
import sys
from datetime import datetime, timezone
from pathlib import Path

src, out = Path(sys.argv[1]), Path(sys.argv[2])
tag, repo = os.environ["TAG"], os.environ["REPO"]
root = Path(__file__).resolve().parent.parent

version = json.loads((root / "src-tauri/tauri.conf.json").read_text())["version"]
if tag != f"v{version}":
    sys.exit(f"tag {tag} does not match tauri.conf.json version {version}; bump the version first")

out.mkdir(parents=True, exist_ok=True)
base = f"https://github.com/{repo}/releases/download/{tag}"


def one(pattern: str) -> Path:
    found = sorted(src.rglob(pattern))
    if len(found) != 1:
        sys.exit(f"expected exactly one {pattern} in {src}, found {[str(f) for f in found]}")
    return found[0]


def publish(path: Path, name: str) -> str:
    shutil.copy2(path, out / name)
    print(f"  {path.name} -> {name}")
    return f"{base}/{name}"


def signature(path: Path) -> str:
    sig = path.with_name(path.name + ".sig")
    if not sig.exists():
        sys.exit(f"missing {sig.name}: is the TAURI_SIGNING_PRIVATE_KEY secret set?")
    return sig.read_text().strip()


stem = f"Bulk-PDF-Toolbox_{version}"

# Installers for first-time downloads.
publish(one("*.dmg"), f"{stem}_aarch64.dmg")
win_setup = one("*-setup.exe")
win_url = publish(win_setup, f"{stem}_x64-setup.exe")

# Updater payloads. On Windows the NSIS installer itself is the update.
mac_bundle = one("*.app.tar.gz")
mac_url = publish(mac_bundle, f"{stem}_aarch64.app.tar.gz")

manifest = {
    "version": version,
    "pub_date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": {
        "darwin-aarch64": {"url": mac_url, "signature": signature(mac_bundle)},
        "windows-x86_64": {"url": win_url, "signature": signature(win_setup)},
    },
}
(out / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(json.dumps(manifest, indent=2))
