"""Verify the installer and updater assets produced by scripts/build-release.ps1."""

import hashlib
import mmap
from pathlib import Path
import subprocess
import zipfile


root = Path(__file__).resolve().parents[2]
dist = root / "dist"
installer = dist / "ZorUI-Setup.exe"
updater = dist / "zorui-app.zip"

checksums = []
for artifact in (installer, updater):
    with artifact.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    checksums.append(f"{digest}  {artifact.name}")
if (dist / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines() != checksums:
    raise SystemExit("SHA256SUMS.txt does not match the release assets")

tracked_files = subprocess.check_output(
    ["git", "ls-files", "-z", "--", "scripts", "flowlauncher", "glazewm", "assets"],
    cwd=root,
).decode("utf-8").rstrip("\0").split("\0")
source_files = {"install.ps1", "uninstall.ps1", "LICENSE", *tracked_files}
binaries = {"zorui.exe", "zorui-svc.exe"}
expected = source_files | binaries

with zipfile.ZipFile(updater) as archive:
    files = {}
    for entry in archive.infolist():
        if entry.is_dir():
            continue
        name = entry.filename.replace("\\", "/")
        if name in files:
            raise SystemExit(f"Duplicate updater ZIP entry: {name}")
        files[name] = entry

    missing = sorted(expected - files.keys())
    extra = sorted(files.keys() - expected)
    if missing or extra:
        raise SystemExit(f"Unexpected updater ZIP contents. Missing: {missing}. Extra: {extra}.")

    for name in sorted(source_files):
        if archive.read(files[name]) != (root / name).read_bytes():
            raise SystemExit(f"Updater ZIP entry differs from the checkout: {name}")

    release_target = root / "native/zor-ui/target/public-release/release"
    for name in sorted(binaries):
        if archive.read(files[name]) != (release_target / name).read_bytes():
            raise SystemExit(f"Updater ZIP entry differs from the public release build: {name}")

with installer.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
    if image[:2] != b"MZ" or image.find(updater.read_bytes()) == -1:
        raise SystemExit("ZorUI-Setup.exe must be a Windows executable containing the exact updater ZIP")

print(f"Verified both SHA-256 digests, all {len(files)} ZIP files, and the installer payload.")
