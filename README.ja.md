<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>すべてのフォルダーを、それぞれの引き出しに。</strong></p>

<p align="center">Linux、Windows、macOS 向けのネイティブファイルマネージャー · プレアルファ · <em>My PC, My Software</em> のプロジェクト #004</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera を気に入っていただけましたか？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Ko-fi で開発を支援" src="https://img.shields.io/badge/Ko--fi%20%E3%81%A7%E9%96%8B%E7%99%BA%E3%82%92%E6%94%AF%E6%8F%B4-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <b>日本語</b> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#主な機能">主な機能</a> ·
  <a href="#カスタマイズ">カスタマイズ</a> ·
  <a href="#my-pc-my-software">プロジェクトについて</a> ·
  <a href="#cajonera-073-をダウンロード">ダウンロード</a> ·
  <a href="#パフォーマンス">パフォーマンス</a> ·
  <a href="#ai-でインストール">AI でインストール</a> ·
  <a href="#手動インストール">手動インストール</a> ·
  <a href="#ショートカット">ショートカット</a>
</p>

**状況：** v0.8.0 では、パネルごとのタブバー、ガイド付きの分割ドッキング、複数ウィンドウ間のタブドラッグ（`Ctrl+N`）、ネットワーク一覧の修正が加わりました。[issue を作成](https://github.com/javicordero/cajonera/issues/new)するか、[X](https://x.com/javicordero_dev) でご連絡ください。

[![Cajonera の動作：中身がのぞくフォルダー、階層をたどるドラッグ、4 つのペイン、ごみ箱に入る紙の玉](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[音声付きの動画をダウンロード](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## 主な機能

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="写真をドラッグして 4 階層のフォルダーを次々に開き、最後に開いたフォルダーに 1 回の操作でドロップする様子"><br><b>フォルダーとサブフォルダーの間でファイルを移動</b><br>ファイルをフォルダーに重ねると、サブフォルダーが次々に開きます。1 回の操作で好きな場所にドロップできます。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="3 つのフォルダーのポスター、ドキュメント、メディアを引き出しに集め、1 つを取り出して残りを 4 つ目のフォルダーに移動する様子"><br><b>引き出し</b><br>複数のフォルダーからファイルを集め、まとめて 1 か所にコピーまたは移動できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="カーソルを重ねると写真がのぞくフォルダー"><br><b>中身が見えるフォルダー</b><br>カーソルを重ねると、ファイルが顔を出します。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="範囲選択した 3 枚の写真を重ねてフォルダーにドラッグする様子"><br><b>ファイルを重ねてドラッグ</b><br>複数選択して一度に移動できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="ウィンドウを最大 4 つのペインに分割し、写真を別のペインにドラッグする様子"><br><b>複数のペイン</b><br>1 つ、左右 2 つ、上下 2 つ、3 つ、4 つ。ペイン間でファイルをドラッグし、レイアウトを保存できます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="フォルダーを写真表示に切り替え、3 年分をスクロールしてある月に戻る様子"><br><b>写真表示</b><br>画像を切り抜かずに表示し、タイムラインで好きな年月に移動できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="安全なキャッシュを整理し、「大きな項目」で大きなダウンロードを選ぶ様子"><br><b>空き容量を増やす</b><br>安全なキャッシュを消去し、削除する前に容量の大きい項目を確認できます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="ドキュメントを丸めて紙の玉にし、ごみ箱に投げ入れる様子"><br><b>ごみ箱に投げる</b><br>ファイルを丸めてシュート。愛すべき無駄機能です。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="アイコンが大きくなり、各ファイルのページ、カバー、フレームが見える「ダウンロード」フォルダー"><br><b>どのファイルかひと目でわかる</b><br>中のページ、カバー、フレーム、または種類のアイコンが見えます。</td>
  </tr>
</table>

- **ホーム**：新しいタブに、ピン留めしたファイルやフォルダー、お気に入り、レイアウト、最近使った項目、ディスクを表示し、入力欄から任意のフォルダーへ移動できます。
- **カテゴリ別の検索**：インデックス不要で、サムネイルとキーボード操作に対応。現在のフォルダーまたはサブフォルダーを検索します。
- **検索できるコンテキストメニュー**：右クリックしてそのまま入力すると操作を探せ、よく使う操作は上部に固定できます。
- **ウェブブックマーク**：フォルダーの隣で、リンクをコレクションに保存できます。
- **接続デバイス**：KDE Connect でファイルを送信し、利用可能な場合はペアリング済みの SFTP デバイスを閲覧できます。
- **ネットワークの場所**：システムの既存のネットワークマウントと、Windows に記憶された接続をサイドバーから開けます。Cajonera はサーバーの検出や接続の作成を行いません。
- **表示**：詳細、リスト、アイコン、カラム、種類別のグループ化、フォルダーサイズ、タブ、プレビュー（`F11`）。フォルダーごとに表示と並び順を記憶し、中のフォルダーにも適用できます（`Ctrl+Shift+S`）。
- **便利な詳細情報**：「プロパティ」でファイル形式を確認し、パンくずリストでパスを補完し、フォルダーのアイコンと色を変更できます。
- **自分好みのツールバー**：右クリックして、表示する操作、順序、テキストの有無を選べます。
- **安全な操作**：競合の処理、進行状況、キャンセル、復元できるごみ箱。
- **デスクトップになじむ**：ダーク、ライト、システムのテーマ。英語、スペイン語、フランス語、ドイツ語、イタリア語、ブラジルポルトガル語、簡体字中国語、繁体字中国語、日本語、韓国語に対応。

## カスタマイズ

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="「設定」で Cajonera をダーク、ライト、ダークグレーに切り替え、カラーホイールでアクセントカラーと背景の色合いを選び、背景画像を追加してウィンドウの不透明度を下げる様子"><br><b>自分好みに</b><br>ライト、ダーク、ダークグレーのテーマ、アクセントカラー、背景の色合いを選び、背景画像を追加してウィンドウの不透明度を調整できます。すべてリアルタイムでプレビューされます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="プロパティウィンドウでサイドバーをカスタマイズし、タグを表示し、デバイスを下部パネルにドラッグし、アイコンと色を選び、セクションの区切り線を有効にする様子"><br><b>思いどおりのサイドバー</b><br>セクションを上部と下部のパネルに配置し、アイコンと色を選び、タグと最近使った項目を表示し、密度を設定できます。</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software：画面に 4 8 15 16 23 42 と入力する昔のコンピューター"></a></p>

Cajonera は **My PC, My Software** のプロジェクト **#004** です。

その他のプロジェクト：

- **#001** [Capturador](https://github.com/javicordero/capturador): スクリーンショットの一括撮影。
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): 入力中にコマンドを提案するターミナル。
- **#003** [Marco](https://github.com/javicordero/marco): 写真から文字をコピーできる画像ビューアー。

始まりはこうでした：

何かを作りたいのに、何を作るか決められませんでした。そこで思いました。いっそ全部作ればいいのでは？

まっさらな Arch Linux から始めて、必要なアプリを 1 つずつ作り始めました。

[My PC, My Software を見る →](https://mypcmysoftware.com/en/)

## Cajonera 0.8.0 をダウンロード

Linux では glibc 2.35 以降（Ubuntu 22.04 以降）が必要です。Windows のインストーラーはユーザー単位で、署名がないため SmartScreen の警告が表示されることがあります。

| プラットフォーム | 直接ダウンロード |
| --- | --- |
| Windows x64 | [インストーラー (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [パッケージ (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [パッケージ (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [ユーザー単位のインストール (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (試験的) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (試験的) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [リリースノート](docs/release-notes-0.8.0.md)

実際の KDE Plasma デスクトップと、より多くの Windows パソコンでのテストがまだ必要です。どんな報告でも助かります。

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#cajonera-073-をダウンロード), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

You can also build the app from source and package the ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Install for the current user in `~/Applications`. The installer asks interactively, with `[y/N]` defaulting to No, before changing the default file manager; it creates an automatic backup and can cleanly restore Finder:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.8.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

The bundle has a provisional ad-hoc signature only: it has no Developer ID signature or notarization. The app does not update itself: download the new ZIP of each version.

## パフォーマンス

Cajonera は [Rune](https://github.com/anomalyco/rune) を使って Rust で書かれており、ブラウザーを内蔵していません。大きなフォルダーは順次読み込まれ、見えている部分だけが描画されます。

**Windows 11 · デスクトップ PC · Ryzen 7 7800X3D · RTX 4080 SUPER**

| 測定項目 | 結果 |
| :--- | ---: |
| 最初のフレーム（中央値、6 回起動） | **0.23 秒** |
| 待機時のメモリ | **115 MiB** |
| 10,000 項目でのメモリ | **121 MiB** |
| 待機時の CPU | 1 コアの **0.1%** |

これは高速なパソコンでのデモ用シーンの値で、実際のフォルダーではありません。基準のノートパソコン（HP Pavilion 15）ではまだ測定していません。[測定方法と詳細](docs/performance.md)。

## AI でインストール

Linux でソースからインストールするには、ターミナルを使えるエージェントに次のブロックを貼り付けてください。

```text
次の公開リポジトリから、私の Linux ユーザーに Cajonera をインストールしてください：
https://github.com/javicordero/cajonera (v0.8.0).
docs/install.md の要件を確認してください。rustup は rust-toolchain.toml から
Rust 1.100.1 を選択します。Linux では libxkbcommon、wayland、動作する
Vulkan ドライバーが必要です。クリーンなコピーを使い、sudo は使わないでください。
リポジトリのルートで実行し、失敗した手順があれば中止してください：
cargo build --release --locked -p cajonera
./packaging/install.sh
実行ファイルとデスクトップエントリを確認してください：
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
開き方、または不足しているものを教えてください。
```

## 手動インストール

Linux パッケージを[ダウンロード](#cajonera-073-をダウンロード)したら、お使いのディストリビューションのコマンドを実行します。`.rpm` は署名されていません：

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

自分でビルドする場合：

[rustup](https://rustup.rs/)（リポジトリは Rust **1.100.1** に固定）と Git が必要です。Linux では `libxkbcommon`、`wayland`、動作する Vulkan ドライバーも必要です。PATH に `ffprobe` と `pdfinfo` があると、「プロパティ」にメディアと PDF の詳細が追加で表示されます。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux、~/.local にインストール
```

Windows x64 の実行ファイルは `target\release\cajonera.exe` です。パッケージの作成方法は[パッケージング](packaging/README.md)を参照してください。

## ショートカット

| 操作 | キー |
| --- | --- |
| 新しいタブ / タブを閉じる | `Ctrl+T` / `Ctrl+W` |
| タブを左 / 右に移動 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新しいウィンドウ | `Ctrl+N` |
| 右 / 下に分割 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1、左右 2、上下 2、3、4 ペイン | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| ペイン 1–4 に移動 / ペインを閉じる | `Alt+1…4` / `Alt+Shift+W` |
| 場所を編集 / 検索 | `Ctrl+L` / `Ctrl+F` |
| サブフォルダーを検索 | `Ctrl+Shift+F` |
| 隠しファイル | `Ctrl+H` |
| プレビュー / プロパティ | `F11` / `Alt+Enter` |
| ここでターミナルを開く / 設定 | `F4` / `Ctrl+,` |

[すべてのショートカット](docs/shortcuts.md).

## ドキュメントとプライバシー

Cajonera にはアカウントもテレメトリもありません。設定、セッション、サムネイルはお使いのコンピューターに保存され、削除したファイルはシステムのごみ箱に入り、検索はインデックスを保持しません。

[インストール](docs/install.md) · [ビルド](docs/build.md) · [機能](docs/features.md) · [アーキテクチャ](docs/architecture.md) · [デザイン](docs/design.md) · [パフォーマンス](docs/performance.md) · [MIT ライセンス](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
