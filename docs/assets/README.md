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

Charts for the performance section of the READMEs: `open-folder.webp` (2400 ×
1200 px) and `file-operations.webp` (2400 × 1840 px) in English, with a `-<tag>`
suffix for each of the other nine languages. Lossless WebP with transparent
corners, rendered from HTML with the app's colors and Inter; Chinese, Japanese
and Korean use the Windows interface fonts. The figures and their limits are in
[`docs/performance.md`](../performance.md). SHA-256:

- `file-operations.webp`:
  `d20eec56d0729866e83b0b8d1e2584ec5c2d1d8945ce0bec030486c64e705621`
- `file-operations-de.webp`:
  `62a422d537dc79971de8b6cc1c4994d1a3d94128c50fe090a32d1dfdb76c0ffe`
- `file-operations-es.webp`:
  `3096783a81527d92163cf818b4de7240056c15a59595f96cdb4c82fce742f373`
- `file-operations-fr.webp`:
  `7ffac8caa51c428837a5b962559936bd9357168a468a65a7614377ee22b0a03d`
- `file-operations-it.webp`:
  `56ac4da8676f53a49f5352fffb2f587d7be1421de00b91ed1d825a9dd89e2310`
- `file-operations-ja.webp`:
  `542aea5c0b49b8619b148c3a3531b308f976165b66e235130f30bf283dedc1cd`
- `file-operations-ko.webp`:
  `e8115da7102b9c774533ae76fb30aa738106fe757f55220b053dd9684a23d3a3`
- `file-operations-pt-BR.webp`:
  `86f7847eb399ed1b7275e2efe61c7b7355b972aee4a461f340751305e75f7534`
- `file-operations-zh-CN.webp`:
  `33a834246f95fee7c5c56bbb42a54dc7f7e575d13013ec8e0cfe04f190661bc5`
- `file-operations-zh-TW.webp`:
  `226b895ccd4c81c3dc356cbc755d0d551ed26558a0d903a0d117f52ca2c06314`
- `open-folder.webp`:
  `8d0b2265ed8817a8e4be113ee556075054ac16f488c48e6e423b5ff29326529d`
- `open-folder-de.webp`:
  `73a596383eb475a6d94bc8731a2d60432564e7f7d37cb483abae94c697372267`
- `open-folder-es.webp`:
  `0e1c1227a6eeca3097fe939779b2d4996d148e8e3dfaf4b2a0fc15d447ca5026`
- `open-folder-fr.webp`:
  `8c84f2badbd9dc8c10cdb3462b1edc7cddb49bc955a1edaa9b5de308dd8110c5`
- `open-folder-it.webp`:
  `925f00a966d47b7a810a3b7ccc02c894728947670b407033931f00a60027b4d6`
- `open-folder-ja.webp`:
  `f48657e0f27f00479209b9182d277b583947d55e389fe55772e1789601aa2927`
- `open-folder-ko.webp`:
  `d4c4e073483d24d0f48be6608e718a4d618178f8c15ce7df020c0d6422912e4b`
- `open-folder-pt-BR.webp`:
  `09903d480dddd96abd9671a38c1fcc10227cff62a72c26ef14357ad7daafc21b`
- `open-folder-zh-CN.webp`:
  `5a1c17f771a17449a555c27522f0748eb444aded34b7ccd938eb3f0e1b2f7764`
- `open-folder-zh-TW.webp`:
  `e822f54e1452189b07aeb24f31767b4649a95e43a7d2e4401d99b98dd81b782b`
