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
960 × 540 px for the nine full-width ones (`drawer`, `tabs`, `cascade`,
`search`, `palette`, `archives`, `quick-look-copy`, `quick-look-code`,
`copies-wait`) and 720 × 405 px for the rest.

They show the real app: recordings of Cajonera 0.7.3 (the tab, home and cascade
scenes, with the tab bars released in 0.8.0) with sample files, in a fixed frame
and with no labels or effects. Only the pointer is drawn on top. `palette` was
recorded offscreen from the development version after 0.8.1, with the keyboard
only and no pointer. `archives` was recorded offscreen from 0.8.2: the main window
and the one that chooses the folder are two takes of the same script, put together
where the app opens that window. `archives-extract` and `archives-compress` were
recorded the same way, in one take each. `quick-look-copy` was recorded offscreen
from the development version after 0.8.3, in one take. `quick-look-code` was
recorded offscreen from the development version after 0.11.0, in one take, with
sample Rust, CSV and JSON files. `copies-wait` was rendered offscreen from the
development version after 0.11.0 with sample files. `themes` is a sequence of
screenshots. The cats in the sample files are original illustrations
made for these videos.

`Cajonera-004.mp4` and `Cajonera-004-es.mp4` in the repository root are the video
linked from the top of each README, edited from the same recordings with a
camera, keycaps and labels, and the `.webp` next to each one is its silent
preview. In the video, the NAS, phone and operating system scenes are
illustrations, not recordings.

## `performance/`

Charts for the performance section of the READMEs: `window.webp`
(2400 × 2502 px), `file-operations.webp` (2400 × 2576 px) and `archives.webp`
(2400 × 1864 px) in English, with a `-<tag>` suffix for each of the other nine languages. Lossless
WebP with transparent corners, rendered from HTML with the app's colors and
Inter; Chinese, Japanese and Korean use the Windows interface fonts. The figures
and their limits are in [`docs/performance.md`](../performance.md). SHA-256:

- `archives-de.webp`:
  `ebdf17f4671e4b4a891600d290a4e62647dc6dbbe07b5a1c3a47e4d90e17ffcf`
- `archives-es.webp`:
  `fada6f6514b927174ff3871cdfe5cbe6a3f32649873548a984e91aa43c1b66e7`
- `archives-fr.webp`:
  `97e006a4ac005d60d3dd9d0accf03d3a5656c7bf584630a826851f97534c132c`
- `archives-it.webp`:
  `8e40bd2dd587a97e5983d0e93fedf058ff71647ce509ce34da3c6e5ed33ddd24`
- `archives-ja.webp`:
  `cfbada0d5c6b8217f2204ad079e29def4b950199c685cc58ee3af1302b225591`
- `archives-ko.webp`:
  `599d4b44a64a2620a4956c7e99672ff73d26673abaa9b36cf3c659b73b2309db`
- `archives-pt-BR.webp`:
  `a52a6dd934c3d312665ad8480eb0882652056d25fe19ef4b1e7f72b78210af24`
- `archives-zh-CN.webp`:
  `437d17e6c6270084d99a989c8769186807373aeb79a7e213add984099bf4f460`
- `archives-zh-TW.webp`:
  `7ddd0ed817d90afedcd7620b06e93ea156ae0facbc5b2fb04dfdc2cfa41e568f`
- `archives.webp`:
  `8657382fcebf88fa4cfdc1f5aef35ac4f9faa1597d9f18fa471fc8d61627234b`
- `file-operations-de.webp`:
  `41ab58c45a68ec877e5d9d5b238826bca4564d14de50e4f554257ebadd3423a0`
- `file-operations-es.webp`:
  `acc41a9e2ee11d44af3654f4585cb4c9f42e2498481625700dc2038f20b9e39a`
- `file-operations-fr.webp`:
  `8b53390e79efd927272005a8f32af349373fdcff8ec0ff497211930dc6acb014`
- `file-operations-it.webp`:
  `ebd0a9463882d552fe019cb6ea81eecbac5724d30bdcab76f26a08a7f4155b1a`
- `file-operations-ja.webp`:
  `aa38a1c17b5f96de2c282467136a527ae0017e6738e9ae0cddbb5a7bafec5788`
- `file-operations-ko.webp`:
  `26e7f9ddf3447a3c9fa0433afb7404606a05ce122154a8f94e40cda676ee152c`
- `file-operations-pt-BR.webp`:
  `9fc29f964f96896c639dfe18ebcb9867eb4d22af417719d456b9f70f0ed3c048`
- `file-operations-zh-CN.webp`:
  `8567a140b0aa8701bfa1fbf35b05319fecc4f1749aa1e3f4fa9d37ba0c638d8c`
- `file-operations-zh-TW.webp`:
  `6b4966b60b7d3b2410e3df1c0f7514063c2f2579fcc1d82ec64e01cb2c01a4ea`
- `file-operations.webp`:
  `5429112e6da63ad71e59f5cc25bc4041b0d90228b2d14f21ca5babc29e006223`
- `window-de.webp`:
  `41603fce596aeb93b8cbbaace9d3b5d32424f453326cd54013e315954faa27a7`
- `window-es.webp`:
  `872cc3525069de4ed30cf274b4e3c916d625f0a82a43b340d9a8d360f32d3e62`
- `window-fr.webp`:
  `2ca755a533310cdecaf580811a00d710eca685e25705ba617b2bb89307c69806`
- `window-it.webp`:
  `d5ee03c5b242f198c8945d41cda85a0bb2867a354ffab7ac976b22841b57d6ff`
- `window-ja.webp`:
  `ba99ffd6a8152525445097a763d8d49e24c47f28b8e7d789150959dfef28d56c`
- `window-ko.webp`:
  `15b80049cf47d444f55006f6fb65384e8045b2a3e4c6298a41f1e2fb02b4bef4`
- `window-pt-BR.webp`:
  `6b8e8fc042afdb916dae046b2bd62448f4b5baf2d3d5b08fe796580b778f1843`
- `window-zh-CN.webp`:
  `101fee9bcf34ae66ee7f6d417dca5f3e04161e52accb844ab3cfff7fc59b4df7`
- `window-zh-TW.webp`:
  `be79a367d341b4bfc6396e1f66575277eb6c6111e44e3e4d6845590b07e1d691`
- `window.webp`:
  `8008881a7c268e9f2f3c5808bc60052b26ab154f42e779ab65ea21a462351cbf`
