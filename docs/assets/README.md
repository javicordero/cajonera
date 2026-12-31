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

Charts for the performance section of the READMEs: `window.webp`
(2400 × 2576 px), `file-operations.webp` (2400 × 2632 px) and `archives.webp`
(2400 × 1920 px) in English, with a `-<tag>` suffix for each of the other nine languages. Lossless
WebP with transparent corners, rendered from HTML with the app's colors and
Inter; Chinese, Japanese and Korean use the Windows interface fonts. The figures
and their limits are in [`docs/performance.md`](../performance.md). SHA-256:

- `archives-de.webp`:
  `548d98addc0ed56c0e396ba6893f5c7e8f3aba3df898ee2b0984acc9f30ee590`
- `archives-es.webp`:
  `937466c201728b750c15a9bca33544e4538ab8428134e57e19334f0cc5890513`
- `archives-fr.webp`:
  `6bc435cd7d9c1c13373e88ce37deb1a18bff5e85dce3402dc26818784f8770f1`
- `archives-it.webp`:
  `010cd6c383a77bc72f74c5feb01e5294317bcd7a06f498b056fef75512aab750`
- `archives-ja.webp`:
  `855c4c91da6737766e4af8013389e4715df6758b3e08ceb2bf18d1261c5d2f9c`
- `archives-ko.webp`:
  `d728d27cc727c48c8923cc07a9cc424ae8ca6f81700094abbcec802bf432920c`
- `archives-pt-BR.webp`:
  `a6e9cab8209cb89ee48fdb349932085b74281ccfe1a0a2f739411f0f2b062b89`
- `archives-zh-CN.webp`:
  `20ea1fb97c3354e84698005d5263b9bc3dc3e0bcf384648ab4fc7c665567aa08`
- `archives-zh-TW.webp`:
  `94d606e2fd77a49207d86acbad650a61f5d8db3965e355a42ae5b2423819e16e`
- `archives.webp`:
  `4d03ca6045e4a828692f96c005fd9292f1f3d3909a3ba16c18a6cc392d00e5c9`
- `file-operations-de.webp`:
  `db8773fe7fff529e94983ef75f5fdd5eacdf675692094fc7fb2873a393edc722`
- `file-operations-es.webp`:
  `09a909aaf5e095b750286b13134231097b97b6cdd6f56d7b028a9ef93b8795be`
- `file-operations-fr.webp`:
  `6bfbf4f8e8dbee26f876cf582e46fc964fbb05d2d3275d5b202b58126b5f48f6`
- `file-operations-it.webp`:
  `8a2c3239c24026da6d74a4d48a44ade45974d99f66ebc960d01517f851cfd14b`
- `file-operations-ja.webp`:
  `b1641d55b56ee8c0f768ccfa554e4d4f965114257df1875121a5f7f8c5b6b628`
- `file-operations-ko.webp`:
  `82b5cdf114234bb994163dae52c3434abe7d3ece2d90ccf7c2a0ae1d5962cfa0`
- `file-operations-pt-BR.webp`:
  `c8696d1ce8222753b0717f12392e3e194120b85fff21959ff25b29339e048dd4`
- `file-operations-zh-CN.webp`:
  `a6085924f75ed15601ae5b9ff2f234526a6206ee485d4fa31621212caa334180`
- `file-operations-zh-TW.webp`:
  `e4f5fe16afc5c664fbde8b588d154f492be3a69c6c138b21ec69f2e3ecb7e9fa`
- `file-operations.webp`:
  `5dd27d4c64d4d0d87673c929985f1ae513e3187afd76406a8f3bfde11f20c611`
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
