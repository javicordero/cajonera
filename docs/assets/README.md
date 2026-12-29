# Documentation assets

- `cajonera-icon.png` is the official Cajonera icon, copied byte for byte from
  the shared icon registry (`projects/cajonera/identity/icon.png`, state: published)
  of the Rune Desktop Guidelines. 36 × 32 px, RGBA. SHA-256:
  `9d66dc42ac6dbc2d09f11317c5c3b5dd9d349e2499188688e64eed8c54d6ccbe`.
  Do not recolor, resize or redraw it.
- `cajonera-header-light.png` is the README header variant for GitHub's light
  theme: the same glyph over an opaque `#141724` plate. Only transparent
  pixels are filled; every glyph pixel keeps its exact color. It is used only
  in light mode (`<picture>` with `prefers-color-scheme`), never in both
  themes.

Glyph contrast, measured per pixel with alpha compositing and WCAG relative
luminance (threshold 3:1):

| Background | Median | Area below 3:1 |
| --- | ---: | ---: |
| `#0D1117` (GitHub dark) | 8.91:1 | 12.5% |
| `#FFFFFF` (GitHub light) | 2.12:1 | 87.5% |
| `#141724` (plate, light theme) | 8.40:1 | 12.5% |

The indigo shadow (`#5542BA`) is the 12.5% below the threshold: its maximum
contrast against any background is 2.87:1, so it cannot reach 3:1. The body,
paper and border colors pass on the dark backgrounds. The light-theme plate is
the documented exception allowed by the icon procedure.

## `mypc-suite.webp`

Animated banner for the "My PC, My Software" section of every README: the opening
of the project videos, with the vintage computer typing `4 8 15 16 23 42`. It
names no application, so it does not change when new projects are published. The
same file is used, byte for byte, by Capturador, Cacharrito and Marco.

Regenerate from the repository root with Python and Pillow (11.3.0 used):

```sh
python ../mypc-platform/banner-readme.py docs/assets/mypc-suite.webp
```

1040 × 380 px, 15 fps, 10.9 s loop, 154616 bytes. SHA-256:
`cdaffed5e69965c6dbb122b1c179efd8652ab7a0489839a0e34e7af9273ce970`.

## `features/`

Animations for the "Highlights" section of the READMEs: `<name>.webp` in
English (used by every README except the Spanish one) and `<name>-es.webp` in Spanish, 800 × 510 px at 12–15 fps, all with demo
data. They are not screen recordings: the interface is redrawn from the app's
own measurements, colors and strings on a sample desktop. The exception is
`drawer`: its window shows frames rendered by the app itself with sample files,
placed on that same desktop with a redrawn title bar and cursor. Its sample
files use NASA images and posters (NASA/JPL-Caltech) and public-domain paintings
by Hokusai, Van Gogh and Vermeer. `Cajonera-004.mp4`
and `Cajonera-004-es.mp4` in the repository root are the trailer linked from
the top of each README, and the `.webp` next to each one is its silent preview.
