"""Build the raster assets for the LiteSee website.

Usage (from the repository root):

    python site/tools/build_assets.py

Requires Pillow. The icon and screenshot masters live in the app's assets/
and are generated from code, so the website assets are always derived from
those rather than edited by hand.

The social preview card is separate: site/tools/og-card.html is rendered to
site/assets/og-image.png with a headless browser (see site/README.md).
"""

from __future__ import annotations

import shutil
from pathlib import Path

from PIL import Image

SITE = Path(__file__).resolve().parent.parent
ROOT = SITE.parent
ASSETS = SITE / "assets"

ICON_MASTER = ROOT / "assets" / "icon_1024.png"
ICON_ICO = ROOT / "assets" / "AppIcon.ico"
SCREENSHOT = ROOT / "assets" / "screenshots" / "app.png"

# Screenshot widths for the responsive <picture> element.
SHOT_WIDTHS = (960, 1920)


def resize(source: Image.Image, width: int) -> Image.Image:
    height = round(source.height * width / source.width)
    return source.resize((width, height), Image.Resampling.LANCZOS)


def write_icons() -> None:
    icon = Image.open(ICON_MASTER).convert("RGBA")

    icon.resize((512, 512), Image.Resampling.LANCZOS).save(
        ASSETS / "icon-512.png", optimize=True
    )
    icon.resize((256, 256), Image.Resampling.LANCZOS).save(
        ASSETS / "icon-256.png", optimize=True
    )
    icon.resize((32, 32), Image.Resampling.LANCZOS).save(
        ASSETS / "favicon-32.png", optimize=True
    )

    # Apple touch icons are shown on an opaque tile; the dark site background
    # keeps the transparent corners of the rounded app icon looking intentional.
    touch = Image.new("RGBA", (180, 180), "#0b0a16")
    touch.alpha_composite(icon.resize((180, 180), Image.Resampling.LANCZOS))
    touch.convert("RGB").save(ASSETS / "apple-touch-icon.png", optimize=True)

    shutil.copyfile(ICON_ICO, ASSETS / "favicon.ico")


def write_screenshots() -> None:
    shot = Image.open(SCREENSHOT).convert("RGB")
    for width in SHOT_WIDTHS:
        resized = resize(shot, width)
        resized.save(
            ASSETS / f"screenshot-split-{width}.webp",
            format="WEBP",
            quality=88,
            method=6,
        )
        resized.save(
            ASSETS / f"screenshot-split-{width}.png",
            format="PNG",
            optimize=True,
        )


def main() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)
    write_icons()
    write_screenshots()
    for path in sorted(ASSETS.glob("*")):
        print(f"{path.relative_to(ROOT)}  {path.stat().st_size:,} bytes")


if __name__ == "__main__":
    main()
