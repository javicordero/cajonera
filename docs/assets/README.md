# Documentation assets

- `cajonera-icon.png` is the official Cajonera icon, copied byte for byte from
  the shared icon registry (`iconos/file-manager/icon.png`, state: published)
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
screenshots: the project laptop (workbench) and the six project cards, each
with its pixel-art icon, number, official name and role. The Cajonera card
(#003) is highlighted with the lavender accent `#B9A5FF`.

Regenerate from the repository root with Node.js (v26.15.0 used):

```sh
node ../rune-desktop-guidelines/mapa-readme.mjs cajonera docs/assets
```

The script reads `paletas/cajonera.md` and the web assets from the
`my-pc-my-software` repository, and resolves `sharp` (0.35.6) from that
repository's `node_modules`. Guide revision used: `030cf92`
(`git -C ../rune-desktop-guidelines rev-parse --short HEAD`).

Both files are 1200 × 1110 px, RGBA. SHA-256:

- `desktop-en.png` (117642 bytes):
  `59d449443202f94736edaabf97ee8f07ac879012fb65df7b73483069276075f0`
- `desktop-es.png` (120955 bytes):
  `935d295870e72b5fcc3e419356a042b0a2904b6220bd15abf0190b2215d9d429`