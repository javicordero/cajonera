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

Animations for the feature tables of the READMEs: `<name>.webp` in English (used
by every README except the Spanish one) and `<name>-es.webp` in Spanish. 20 fps;
960 × 540 px for the seven full-width ones (`drawer`, `tabs`, `cascade`,
`search`, `palette`, `archives`, `quick-look-copy`) and 720 × 405 px for the rest.

They show the real app: recordings of Cajonera 0.7.3 (the tab, home and cascade
scenes, with the tab bars released in 0.8.0) with sample files, in a fixed frame
and with no labels or effects. Only the pointer is drawn on top. `palette` was
recorded offscreen from the development version after 0.8.1, with the keyboard
only and no pointer. `archives` was recorded offscreen from 0.8.2: the main window
and the one that chooses the folder are two takes of the same script, put together
where the app opens that window. `archives-extract` and `archives-compress` were
recorded the same way, in one take each. `quick-look-copy` was recorded offscreen
from the development version after 0.8.3, in one take. `themes` is a sequence of screenshots. The cats in the sample files are original illustrations
made for these videos.

`Cajonera-004.mp4` and `Cajonera-004-es.mp4` in the repository root are the video
linked from the top of each README, edited from the same recordings with a
camera, keycaps and labels, and the `.webp` next to each one is its silent
preview. In the video, the NAS, phone and operating system scenes are
illustrations, not recordings.

## `performance/`

Charts for the performance section of the READMEs: `window.webp` and
`file-operations.webp` (2400 × 2576 px) and `archives.webp` (2400 × 1864 px) in
English, with a `-<tag>` suffix for each of the other nine languages. Lossless
WebP with transparent corners, rendered from HTML with the app's colors and
Inter; Chinese, Japanese and Korean use the Windows interface fonts. The figures
and their limits are in [`docs/performance.md`](../performance.md). SHA-256:

- `archives-de.webp`:
  `775197f3ff021139f23e28ff18a75d283ced73ba85da1625a1c97e91d6d7d092`
- `archives-es.webp`:
  `e7317fe6f16b1fba63030aaab61646198495d72ab7578c88c8180264d1673b10`
- `archives-fr.webp`:
  `5bfbdba5ffbfcd96c1104cad8e0a3e60ac20b7bcd01f95a6c208b4ba4740eb75`
- `archives-it.webp`:
  `ed01045e831ddc0df77fca21b28b17ae852a110e74e3c10d1b80eece6e21fc44`
- `archives-ja.webp`:
  `9af834f8f8860cbbee2ea066d5ccdeeffa9cf0823326d8f7265931f073068e06`
- `archives-ko.webp`:
  `ba513efeffb82c2df93237fdb2821f782916f38780fd93f62fa561a7d8b1e403`
- `archives-pt-BR.webp`:
  `694895c385e489f00aa2428bf4412b453b32021d6a4eeb04d0f16d6e96f2498c`
- `archives-zh-CN.webp`:
  `ef8bb471d822a01cb05ae0aa5384a9d6761eb6f7bb0256e03b82cee12b38bab8`
- `archives-zh-TW.webp`:
  `9565236f582cbf2e64ad995bb23f1313e6905e7a2d39d70b2f52d86d7c214dbe`
- `archives.webp`:
  `a8d3cec5cc244ab158470f58a24adbb9e3c7dc14f2492dff60a2db9cab6851d5`
- `file-operations-de.webp`:
  `c6dce13d8a5ed0a521bb5984e26afd4413644bc07e8a41b3fc8329e26a2a54ba`
- `file-operations-es.webp`:
  `eda29b460fa2972343c0571702699d421967e332e326f7169eae70b076652f4a`
- `file-operations-fr.webp`:
  `a8d2be86473be3ccced9d15e5892bdf726f2d152ecca5d6f4a4733ecd92a0262`
- `file-operations-it.webp`:
  `f675a1cbf142537deccf02b3bdfd34562a31714546b65eb17a9cfeda53d7640b`
- `file-operations-ja.webp`:
  `993d8f59d45da9c28d8f548e786791bd76c2f4dad9a804112bc684a7118d9ce7`
- `file-operations-ko.webp`:
  `2f1125e2c74b6fb4edf2173f2d48d7933bb7d446dc63a120bcbb739532fcd442`
- `file-operations-pt-BR.webp`:
  `7f35a15ab60e14ce9fd7377480906fbf3dd86a4b79338b120e898b574aaf026d`
- `file-operations-zh-CN.webp`:
  `99b73e943025f45853b44c7172db02d8f83a8108f175993ff8197d1db5decf18`
- `file-operations-zh-TW.webp`:
  `6060286df8a9ee018dd55d9a8488ebc3593c6ff354da2ad8f562d777c0b5cd7c`
- `file-operations.webp`:
  `3c4aedacb0734081e06d2a8613997f59a39cf9fc880e1db8c735f7854fd93deb`
- `window-de.webp`:
  `f689adabdd397e55a1f309b933c5c4cef6dc2f8e943c7b3d4fd077553d712020`
- `window-es.webp`:
  `240b7a652ae20b138fd66cdc2ead0eb80735c0929d708d9d25d36b65d297d2e0`
- `window-fr.webp`:
  `3e2acd231d330ce39ad6afb49d2041c1cada7d97f080dbae84d0a42071bbdc7a`
- `window-it.webp`:
  `407f88bd40ef2c0873e6c4e95a4dfa3426d51d0b07b891508dafcd5327310154`
- `window-ja.webp`:
  `c8d1d4a836b272b69bd6da28ce2cdbcdcafdd7166bbfc7930f8855d019197f89`
- `window-ko.webp`:
  `88ad541ba2fbfa35bc25a6ec99580aacddeac4414d2732078999d9b4e5017680`
- `window-pt-BR.webp`:
  `7b3a0a9fc9c6758239673fdb195153f18c1540cd7fb9b5694fe537050cf481d4`
- `window-zh-CN.webp`:
  `5517e7d5d7798e650a51740589798eb035a5fb4e7dbafbe28310936a02a66655`
- `window-zh-TW.webp`:
  `1d18720d91b61c670027b501e47ea7afb59dfbdaa7443f018c44812d6646bfab`
- `window.webp`:
  `b66459a872c80f600da0d6b413d566d1fc174d54157d51410161cf4e12427796`
