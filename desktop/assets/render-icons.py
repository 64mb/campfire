#!/usr/bin/env python3
"""Render the shared web Campfire artwork at native icon sizes on macOS."""

from pathlib import Path
import struct
import subprocess
import tempfile

ASSETS = Path(__file__).resolve().parent
FAVICON = ASSETS.parents[1] / "web" / "src" / "favicon.svg"


def render(svg, target, size):
    subprocess.run(["vips", "svgload", svg, target, "--scale", str(size / 32)], check=True)


with tempfile.TemporaryDirectory() as temp:
    scratch = Path(temp)
    iconset = scratch / "Campfire.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        render(FAVICON, iconset / f"icon_{size}x{size}.png", size)
        render(FAVICON, iconset / f"icon_{size}x{size}@2x.png", size * 2)
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", ASSETS / "Campfire.icns"], check=True)

    sizes = (16, 24, 32, 48, 64, 128, 256)
    entries = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    images = bytearray()
    for size in sizes:
        png = scratch / f"{size}.png"
        render(FAVICON, png, size)
        data = png.read_bytes()
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), 6 + 16 * len(sizes) + len(images))
        images += data
    (ASSETS / "Campfire.ico").write_bytes(entries + images)

    source = FAVICON.read_text()
    for mode, background, foreground in (("light", "#0a0a0a", "#fafafa"), ("dark", "#fafafa", "#171717")):
        themed = scratch / f"brand-{mode}.svg"
        themed.write_text(source.replace('fill="#171717" stroke="#525259"', f'fill="{background}"').replace('stroke="#fafafa"', f'stroke="{foreground}"'))
        render(themed, ASSETS / f"brand-{mode}.png", 116)
