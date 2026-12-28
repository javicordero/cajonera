#!/usr/bin/env python3
"""Create a signed update from a finished, platform-specific binary."""
import argparse
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", help="e.g. capturador-linux-x86_64")
    parser.add_argument("version", help="stable SemVer, without v")
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--key", required=True, type=Path, help="Ed25519 private PEM")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-z][a-z0-9-]*-(linux|windows|macos)-(x86_64|aarch64)", args.target):
        parser.error("invalid target")
    if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", args.version):
        parser.error("expected a stable version")
    if args.target.rsplit("-", 2)[1] == "macos":
        import zipfile
        if not zipfile.is_zipfile(args.binary):
            parser.error("macOS updates require a ZIP containing the signed .app")
    size = args.binary.stat().st_size
    if not 0 < size <= 512 * 1024**2:
        parser.error("invalid binary size")
    args.output.mkdir(parents=True, exist_ok=True)
    artifact = args.output / f"{args.target}.bin"
    if args.binary.resolve() != artifact.resolve():
        shutil.copyfile(args.binary, artifact)
    digest = hashlib.sha256()
    with artifact.open("rb") as src:
        for chunk in iter(lambda: src.read(1024 * 1024), b""):
            digest.update(chunk)
    data = f"{args.target}\n{args.version}\n{size}\n{digest.hexdigest()}\n".encode("ascii")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "manifest"
        path.write_bytes(data)
        signature = subprocess.check_output([
            "openssl", "pkeyutl", "-sign", "-rawin", "-inkey", args.key, "-in", path
        ])
    if len(signature) != 64:
        parser.error("expected Ed25519 signature")
    (args.output / f"{args.target}.update").write_bytes(signature + data)


if __name__ == "__main__":
    main()
