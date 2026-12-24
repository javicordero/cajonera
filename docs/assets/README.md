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

## `desktop-en.png` and `desktop-es.png`

Project map for the "My PC, My Software" section of the English (`README.md`)
and Spanish (`README.es.md`) READMEs. These are generated images, not
screenshots: the project laptop (workbench) and the ten project cards, each
with its number, official name, role and, when published, pixel-art icon. The
Cajonera card (#004) is highlighted with the lavender accent `#B9A5FF`.

Regenerate from the repository root with Node.js (v24.22.3 used):

```sh
node ../mypc-platform/mapa-readme.mjs cajonera docs/assets
```

The script reads `projects/cajonera/identity/palette.md` and the web assets from the
`my-pc-my-software` repository, and resolves `sharp` (0.35.6) from that
repository's `node_modules`. Guide revision: `0e44f99`
(`git -C ../mypc-platform rev-parse --short HEAD`).

Both files are 1200 × 1486 px, RGBA. SHA-256:

- `desktop-en.png` (153273 bytes):
  `05e5c9eaa1046cd9882aab2900ade304aeeb84aa40df236b6eecd7147db8c6b8`
- `desktop-es.png` (161677 bytes):
  `441e561066f56d3d7a39db364a0a4e7c7438ee41d1ef5ff780290710b0e6f606`

## `features/`

Animations for the "Highlights" section of both READMEs: `<name>.webp` in
English and `<name>-es.webp` in Spanish, 800 × 510 px at 12–15 fps, all with demo
data. They are not screen recordings: the interface is redrawn from the app's
own measurements, colors and strings on a sample desktop. `Cajonera-004.mp4`
and `Cajonera-004-es.mp4` in the repository root are the trailer linked from
the top of each README, and the `.webp` next to each one is its silent preview.
