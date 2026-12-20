#!/usr/bin/env python3
"""Generates packaging/windows/cajonera.ico from the product PNG icons.

Source of truth: assets/icons/png/cajonera-{16,24,32,48,64,128,256}.png, the
product icon assets used by the application. The drawings are not recoloured
or redrawn: the existing PNG bytes are packed into an ICO container.

Pure standard library (struct), so no Pillow is needed.
Idempotent: rewrites the file only if its bytes change.

Usage: python3 packaging/icons/build-windows-icon.py
"""

from __future__ import annotations

import struct
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SOURCE_DIR = REPO / "assets/icons/png"
ICO = REPO / "packaging/windows/cajonera.ico"
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)


def read_png_size(data: bytes, path: Path) -> int:
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path}: not a PNG file")
    width, height, bit_depth, color_type = struct.unpack(">IIBB", data[16:26])
    if width != height or bit_depth != 8 or color_type != 6:
        raise SystemExit(
            f"{path}: expected 8-bit RGBA square PNG, got "
            f"{width}x{height} depth={bit_depth} type={color_type}"
        )
    return width


def main() -> None:
    images: list[tuple[int, bytes]] = []
    for size in ICO_SIZES:
        path = SOURCE_DIR / f"cajonera-{size}.png"
        data = path.read_bytes()
        width = read_png_size(data, path)
        if width != size:
            raise SystemExit(f"{path}: expected {size}x{size}, got {width}x{width}")
        images.append((size, data))

    header = struct.pack("<HHH", 0, 1, len(images))
    offset = len(header) + 16 * len(images)
    entries = b""
    for size, png in images:
        dimension = 0 if size == 256 else size
        entries += struct.pack(
            "<BBBBHHII", dimension, dimension, 0, 0, 1, 32, len(png), offset
        )
        offset += len(png)
    output = header + entries + b"".join(png for _, png in images)

    if ICO.is_file() and ICO.read_bytes() == output:
        print(f"{ICO}: unchanged")
        return
    ICO.parent.mkdir(parents=True, exist_ok=True)
    ICO.write_bytes(output)
    print(f"{ICO}: {len(output)} bytes, sizes {ICO_SIZES}")


if __name__ == "__main__":
    main()
