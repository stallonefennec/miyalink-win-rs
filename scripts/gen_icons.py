#!/usr/bin/env python3
"""Generate MiyaLink amber-squircle lightning icons (PNG + ICO) using only stdlib."""
import os
import struct
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICON_DIR = os.path.join(ROOT, "src-tauri", "icons")


def make_rgba_icon(size: int) -> bytes:
    pixels = bytearray(size * size * 4)
    r = size * 0.22
    half = size / 2.0
    poly = [
        (13.0, 2.0),
        (4.5, 13.5),
        (11.5, 13.5),
        (10.5, 22.0),
        (19.5, 10.5),
        (12.5, 10.5),
    ]
    n = len(poly)
    for y in range(size):
        for x in range(size):
            dx = abs(x + 0.5 - half) - (half - r)
            dy = abs(y + 0.5 - half) - (half - r)
            dist = (max(dx, 0.0) ** 2 + max(dy, 0.0) ** 2) ** 0.5 + min(max(dx, dy), 0.0) - r
            idx = (y * size + x) * 4
            if dist <= 0.5:
                alpha = 255 if dist <= -0.5 else int(max(0, min(255, (0.5 - dist) * 255)))
                nx = (x + 0.5) / size * 24.0
                ny = (y + 0.5) / size * 24.0
                inside = False
                j = n - 1
                for i in range(n):
                    xi, yi = poly[i]
                    xj, yj = poly[j]
                    if ((yi > ny) != (yj > ny)) and (nx < (xj - xi) * (ny - yi) / (yj - yi) + xi):
                        inside = not inside
                    j = i
                if inside:
                    pixels[idx : idx + 4] = bytes((24, 17, 4, alpha))
                else:
                    pixels[idx : idx + 4] = bytes((245, 158, 11, alpha))
    return bytes(pixels)


def encode_png(size: int, rgba: bytes) -> bytes:
    def chunk(ctype: bytes, data: bytes) -> bytes:
        c = ctype + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)

    raw = bytearray()
    stride = size * 4
    for y in range(size):
        raw.append(0)
        raw.extend(rgba[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def encode_ico(png_entries: list[tuple[int, bytes]]) -> bytes:
    count = len(png_entries)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    directory = bytearray()
    payload = bytearray()
    for size, png_bytes in png_entries:
        dim = 0 if size >= 256 else size
        directory.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png_bytes), offset))
        payload.extend(png_bytes)
        offset += len(png_bytes)
    return header + bytes(directory) + bytes(payload)


def main() -> None:
    os.makedirs(ICON_DIR, exist_ok=True)
    sizes = {
        "32x32.png": 32,
        "128x128.png": 128,
        "128x128@2x.png": 256,
        "icon.png": 256,
    }
    generated = {}
    for name, sz in sizes.items():
        png = encode_png(sz, make_rgba_icon(sz))
        generated[sz] = png
        with open(os.path.join(ICON_DIR, name), "wb") as f:
            f.write(png)

    ico_entries = [
        (32, generated[32]),
        (128, generated[128]),
        (256, generated[256]),
    ]
    with open(os.path.join(ICON_DIR, "icon.ico"), "wb") as f:
        f.write(encode_ico(ico_entries))
    print(f"Generated icons in {ICON_DIR}")


if __name__ == "__main__":
    main()
