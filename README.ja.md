<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Linux、Windows、macOS 向けのネイティブファイルマネージャー · プレアルファ · <em>My PC, My Software</em> のプロジェクト #004</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Linux · 0.15.0" src="https://img.shields.io/badge/Linux-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Windows x64 · 0.15.0" src="https://img.shields.io/badge/Windows_x64-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera を気に入っていただけましたか？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Ko-fi で開発を支援" src="https://img.shields.io/badge/Ko--fi%20%E3%81%A7%E9%96%8B%E7%99%BA%E3%82%92%E6%94%AF%E6%8F%B4-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <b>日本語</b> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#機能">機能</a> ·
  <a href="#パフォーマンス">パフォーマンス</a> ·
  <a href="#自分好みに">自分好みに</a> ·
  <a href="#ダウンロード">ダウンロード</a> ·
  <a href="#インストール">インストール</a> ·
  <a href="#ショートカット">ショートカット</a> ·
  <a href="#my-pc-my-software">プロジェクトについて</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera の動作：引き出しに集めたファイル、分割ペインにドラッグしたタブ、中身がのぞくフォルダー、6 つのテーマ、ごみ箱に入る紙の玉"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ 音声付きの動画を見る</b></a> · 2:06 · 1080p60 · 30 MB</p>

**状況**： v0.15.0 はプレアルファ版です。サイドバーの新しいクラウドセクションから rclone リモートをマウントし、CipherNest シークレットフォルダーでファイルを保護し、Linux で KDE/KIO サービスメニューを利用できるほか、並び替えやフォルダーのカスタマイズ機能も拡充されました。[issue を作成](https://github.com/javicordero/cajonera/issues/new)するか、[X](https://x.com/javicordero_dev) でご連絡ください。

## 機能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="「1月」「ポートレート」「デザイン」のファイルを引き出しに入れ、まとめて「セレクト」にコピーする様子"><br><b>引き出し</b><br>別々のフォルダーからファイルを集め、引き出しを開いたまま移動を続けて、まとめて 1 か所にコピーまたは移動できます。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="タブを横、下、上にドラッグして 4 つのペインを作り、Ctrl を押しながら 1 つをコピーする様子"><br><b>ペインになるタブ</b><br>タブを好きな端にドラッグするとそこに固定され、それぞれ独自のタブを持つペインを 4 つまで作れます。<code>Ctrl</code> を押すとコピーになります。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="写真をフォルダーに重ねるとサブフォルダーが次々に開き、3 階層下にドロップする様子"><br><b>次々に開くフォルダー</b><br>ファイルをフォルダーに重ねると、サブフォルダーが順に開きます。1 回のドラッグで好きな深さにドロップできます。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="「デザイン」フォルダーで Ctrl+P を押して Luna と入力し、「アーカイブ」の「8月」にある写真を見つけて移動する様子"><br><b><code>Ctrl+P</code> で PC 全体を検索</b><br>どこにいても、コンピューター内のどこにあるファイルやフォルダーでも見つけて、その場所へ移動します。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J でパレットを開き、split r と入力してウィンドウを分割し、photos と入力して表示を切り替える様子"><br><b><code>Ctrl+J</code> であらゆる操作を</b><br>ペインの分割、サイズ順の並べ替え、フォルダーの作成など、したいことを入力して <code>Enter</code> を押すだけ。ショートカットも横に表示されます。</td>
  </tr>
</table>

## パフォーマンス

Cajonera は [Rune](https://github.com/anomalyco/rune) を使って Rust で書かれており、ブラウザーを内蔵していません。大きなフォルダーは順次読み込まれ、見えている部分だけが描画され、キャッシュや補助プロセスは待機状態になるとメモリを解放します。

**ウィンドウが表示されるまでの時間**。空のフォルダーでも 100 万ファイルのフォルダーでも 50 ms 未満です。

<p align="center"><img src="docs/assets/performance/window-ja.webp" width="100%" alt="ウィンドウが表示されるまでの時間。空のフォルダー：Cajonera 40 ms、RustyFiles 53 ms、Arke 165 ms、エクスプローラー 357 ms。1,000 ファイル：Cajonera 44 ms、RustyFiles 59 ms、Arke 167 ms、エクスプローラー 375 ms。10,000 ファイル：Cajonera 44 ms、RustyFiles 57 ms、Arke 168 ms、エクスプローラー 398 ms。100,000 ファイル：Cajonera 46 ms、RustyFiles 54 ms、Arke 171 ms、エクスプローラー 615 ms。1,000,000 ファイル：Cajonera 42 ms、RustyFiles 61 ms、Arke 173 ms、エクスプローラー 2,692 ms。写真 2,000 枚：Cajonera 40 ms、RustyFiles 62 ms、Arke 167 ms、エクスプローラー 428 ms"></p>

**移動・削除・コピーの時間**。20,000 ファイルの移動は 4.02 s、エクスプローラーは 70.06 s です。削除とごみ箱への移動でも Cajonera が最速でした。未リリースの開発中エンジンでは、小さなファイル 10,001 件と 20,011 件のコピーでも最速でした（暫定値）。

<p align="center"><img src="docs/assets/performance/file-operations-ja.webp" width="100%" alt="移動・削除・コピーの時間。空ファイル 20,000 件の移動：Cajonera 4.02 s、RustyFiles 8.95 s、Arke 14.63 s、エクスプローラー 70.06 s。20,011 ファイルの完全削除：Cajonera 0.66 s、Arke 0.77 s、RustyFiles 0.88 s、エクスプローラー 7.46 s。20,011 ファイルをごみ箱へ移動：Cajonera 0.24 s、RustyFiles 0.25 s、Arke 0.35 s、エクスプローラー 3.02 s。2 GB のファイル 1 個のコピー*：RustyFiles 0.43 s、Cajonera 0.45 s、エクスプローラー 0.48 s、Arke 比較不可。小さなファイル 10,001 件のコピー*：Cajonera 1.29 s、RustyFiles 1.43 s、エクスプローラー 18.98 s、Arke 比較不可。小さなファイル 20,011 件のコピー*：Cajonera 2.72 s、RustyFiles 3.10 s、Arke 3.57 s、エクスプローラー 43.69 s"></p>

**解凍と一覧表示の時間**。10,019 ファイルの ZIP の解凍は 1.28 s、エクスプローラーは 28.62 s です。7z でも Cajonera が最速で、100 万ファイルの一覧は約 0.5 秒です。開発中のエンジンでは、100,000 ファイルの一覧と並べ替えは 29.1 ms で、こちらも最速です（暫定値）。

<p align="center"><img src="docs/assets/performance/archives-ja.webp" width="100%" alt="解凍と一覧表示の時間。10,019 ファイルの ZIP の解凍：Cajonera 1.28 s、RustyFiles 1.62 s、Arke 7.11 s、エクスプローラー 28.62 s。10,000 ファイルの 7z の解凍：Cajonera 2.03 s、RustyFiles 2.24 s。100,000 ファイルの一覧と並べ替え*：Cajonera 29.1 ms、RustyFiles 34.1 ms、Arke 51.7 ms。1,000,000 ファイルの一覧と並べ替え：Cajonera 521 ms、RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe SSD · Microsoft Defender 有効

グラフは一部のテストです。[測定方法と詳細](docs/performance.md)。 \* [エンジンの変更点と制限](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary)。

### その他の機能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z をフォルダーのように開き、Cajonera のウィンドウで Picks に展開し、Portraits フォルダーを RAR に圧縮"><br><b>圧縮・展開ツールをファイルマネージャーに内蔵</b><br>ZIP、7z、RAR、TAR を普通のフォルダーのように開き、好きな場所に展開し、6 つの形式に圧縮できます。別のソフトのインストールは不要です。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Cats.7z の中で写真を 2 枚選び、それだけを展開"><br><b>必要なものだけ取り出す</b><br>アーカイブを開き、ファイルをいくつか選んで、それだけを展開できます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="Portraits フォルダーを別の名前で、7z 形式、最高レベルで圧縮"><br><b>思いどおりに圧縮</b><br>名前、形式、レベル（高速、標準、最高）を選べます。プロセッサのコアを 1 つだけ残してすべて使います。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="タブをウィンドウの外にドラッグすると新しいウィンドウになり、また元に戻る様子"><br><b>ウィンドウ間のタブ</b><br>外にドラッグすると別ウィンドウで開きます。いつでも元に戻せます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="3 枚の写真を重ねてドラッグし、ドロップする前にタブを切り替える様子"><br><b>ファイルを重ねてドラッグ</b><br>複数のファイルをまとめて移動でき、離さずにタブを切り替えられます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="カーソルを重ねると写真がのぞくフォルダー"><br><b>中身が見えるフォルダー</b><br>フォルダーにカーソルを重ねると、開かなくてもファイルが顔を出します。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="スペースキーで写真とテキストファイルを続けてクイックプレビューする様子"><br><b>クイックプレビュー</b><br><code>スペース</code> キーで写真を見たりテキストファイルを読んだりでき、もう一度押すと閉じます。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="プレビューでメモの一文を選択してコピーし、続けて写真を拡大してドラッグで動かす様子"><br><b>ファイルを開かずに、テキストのコピーも写真の拡大や移動も</b><br><code>スペース</code> キーを押し、必要な部分を選択してコピーできます。写真は <code>Ctrl</code> + ホイールで拡大し、ドラッグで移動します。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="構文ハイライトと行番号付きの Rust コード、固定ヘッダーとプレーンテキスト切替を備えた CSV テーブル、折りたたみ可能な JSON ツリー、不正な JSON のエラー表示をクイックプレビューで順に見せる様子"><br><b>コード、CSV テーブル、JSON ツリー、音声・動画までプレビュー内で</b><br>コードは色分けと行番号付きで表示し、CSV/TSV はテーブルとして閲覧、JSON はエラー位置付きでツリー表示できます。クイックプレビューでは音声や動画の再生にも対応します。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="パノラマ、縦長、正方形の画像が並ぶ写真表示を、月ごとにスクロールする様子"><br><b>写真表示</b><br>どの画像も切り抜かずに表示し、タイムラインで好きな月に移動できます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="アイコンが大きくなり、PDF の表紙、表計算、写真、動画のフレーム、本の表紙が見える様子"><br><b>どのファイルかひと目でわかる</b><br>中のページ、カバー、フレーム、または種類のアイコンが見えます。<code>Ctrl</code> + ホイールでサイズを変更します。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="「空き容量を増やす」が同じ写真の 2 つのコピーを見つけ、1 つを選ぶ様子"><br><b>空き容量を増やす</b><br>安全なキャッシュを消去し、容量の大きいファイルを確認し、重複を見つけます。コピーは必ず 1 つ残ります。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="スケッチを丸めた紙の玉がリングに当たり、ごみ箱に入る様子"><br><b>ごみ箱に投げる</b><br>ファイルを丸めてシュート。愛すべき無駄機能です。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="USB Drive が切断されるとコピーが一時停止し、タスクセンターとステータスバーで待機し、再接続後に自動で再開して完了する様子"><br><b>待てるコピー</b><br>コピー中にドライブやネットワーク共有が切断されても、ファイルごとに失敗せず一時停止し、同じドライブが戻ると自動で再開します。</td>
  </tr>
</table>

## 自分好みに

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="同じウィンドウを紫、ライトピンク、緑、ライトブルー、ライトピーチ、ミッドナイトで表示する様子"><br><b>好きな色で</b><br>ダーク、ライト、グレーに、アクセントカラー、背景の色合い、背景画像、不透明度を組み合わせられます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="「ここで記憶」で、あるフォルダーは写真表示、別のフォルダーはリスト表示を保つ様子"><br><b>フォルダーごとの表示</b><br>ここは写真、あちらはリスト。表示と並び順を記憶し、中のフォルダーにも適用できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="フォルダーをホームにピン留めし、非表示のブロックを再表示する様子"><br><b>自分だけのホーム</b><br>新しいタブごとに、ピン留め、お気に入り、レイアウト、最近使った項目、ディスク、タグを表示します。各ブロックは移動も非表示もできます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="コンテキストメニューに入力して「引き出しに入れる」を探し、上部に固定する様子"><br><b>検索できるメニュー</b><br>右クリックしてそのまま入力して操作を探し、よく使う操作は固定できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="「共有」ボタンをツールバーにドラッグする様子"><br><b>自分好みのツールバー</b><br>ボタン、並び順、テキストを表示するものを選べます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="PC 全体の検索のショートカットを Ctrl+P から Ctrl+K に変更する様子"><br><b>自分好みのショートカット</b><br>「設定」で各操作のキーを変更できます。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="ピンクに塗ったフォルダー、猫をアイコンにしたフォルダー、タグ付きのファイル"><br><b>色、アイコン、タグ</b><br>フォルダーに色を付け、画像をアイコンにして、ファイルにタグを付けます。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="サイドバーのセクションのアイコンが、カラーホイールで紫からオレンジに変わる様子"><br><b>思いどおりのサイドバー</b><br>セクションを 2 つのパネルに配置し、アイコン、色、密度を選べます。</td>
  </tr>
</table>

## ほかにもいろいろ

**移動と検索**

- **4 つの表示**：詳細、リスト、アイコン、カラム。フォルダーサイズと隠しファイル（`Ctrl+H`）も表示できます。
- **絞り込み**：種類、日付、サイズで絞り込み、よく使う条件は保存できます。
- **フォルダー内の検索**：入力しながら検索。サブフォルダーを含めることもできます（`Ctrl+Shift+F`）。
- **プレビューパネル**：選んだファイルの画像、テキスト、詳細を表示します（`F11`）。
- **保存したレイアウト**：ペインとフォルダーの組み合わせを、必要なときに開けます。
- **セッション**：前回と同じタブとペインで開きます。`Ctrl+Alt+W` で閉じたタブを戻せます。
- **ウェブブックマーク**：フォルダーの隣で、リンクをコレクションに保存できます。

**ファイルの操作**

- **元に戻すとやり直し**：`Ctrl+Z` と `Ctrl+Shift+Z`。履歴も確認できます（`Ctrl+Alt+Z`）。
- **安心のコピー**：進行状況の表示とキャンセルができ、競合のたびにスキップ、名前の変更、両方とも残す、統合、置き換えから選べます。
- **画像の貼り付け**：`Ctrl+V` で、スクリーンショットやコピーした画像を現在のフォルダーに PNG として保存できます。
- **アーカイブ**：`.zip`、`.tar`、`.tar.gz`、`.tar.xz`、`.tar.zst`、`.7z`、`.rar`（`bsdtar` が利用できる場合は `.iso` も）を読み取り専用フォルダーとして閲覧し、中のファイルを開いたり、アプリ内のフォルダーピッカーで安全に展開したり、ZIP、tar.gz、tar.xz、tar.zst、7z、RAR へ並列圧縮したりできます。
- **ごみ箱**：中身を確認して復元できます。
- **プロパティ**：ディスク上のサイズ、アクセス権、写真・動画・PDF の詳細、SHA-256。

**PC と、つながるもの**

- **ドライブ**：空き容量がひと目でわかります。Linux ではサイドバーからマウントや取り出しができます。
- **ネットワーク**：システムにマウント済みのネットワークフォルダー（SMB、NFS、SSHFS、WebDAV）と、Windows が記憶している接続を開けます。Windows と Linux では、SMB・WebDAV・SFTP サーバーへの接続や、必要に応じた SMB サーバーの検索もできます。
- **スマートフォン**：Linux では KDE Connect でファイルを送信し、ペアリング済みのデバイスを閲覧できます。
- **お使いのシステム**：好きなアプリで開く、フォルダーでターミナルを開く（`F4`）、必要なら Cajonera を既定のファイルマネージャーにする、といったことができます。
- **10 言語**：英語、スペイン語、フランス語、ドイツ語、イタリア語、ブラジルポルトガル語、簡体字中国語、繁体字中国語、日本語、韓国語。

## ダウンロード

**Cajonera 0.15.0**

Linux では glibc 2.35 以降（Ubuntu 22.04 以降）が必要です。Windows のインストーラーはユーザー単位で、署名がないため SmartScreen の警告が表示されることがあります。SignPath Foundation による無料の署名を申請中です：[Code signing policy](docs/code-signing-policy.md)（英語）。

| プラットフォーム | 直接ダウンロード |
| --- | --- |
| Windows x64 | [インストーラー (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [パッケージ (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera_0.15.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [パッケージ (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera-0.15.0-1.x86_64.rpm) |
| Linux x86_64 | [ユーザー単位のインストール (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.AppImage) |
| macOS · Apple Silicon (試験的) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-arm64.zip) |
| macOS · Intel (試験的) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-x86_64.zip) |

Windows 用のポータブル ZIP は、書き込み可能なフォルダーに展開して使います。`portable.txt` を実行ファイルの隣に置いておくと、設定、状態、キャッシュが `data/` に保存されます。削除すると `%APPDATA%` と `%LOCALAPPDATA%` に戻りますが、データは移行されません。更新するときは新しい ZIP をダウンロードし、`data/` を残してください。

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.0/SHA256SUMS) · [リリースノート](docs/release-notes-0.15.0.md)

実際の KDE Plasma デスクトップと、より多くの Windows パソコンでのテストがまだ必要です。どんな報告でも助かります。

## インストール

Windows ではインストーラーを開きます。Linux では、ダウンロードしたパッケージがある場所で、お使いのディストリビューションのコマンドを実行します（`.rpm` は署名されていません）：

```sh
sudo apt install ./cajonera_0.15.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.0-1.x86_64.rpm      # openSUSE
```

NixOS、または Nix flakes を有効にした他の Linux では:

```sh
nix run github:javicordero/cajonera
```

`nix build`、`nix develop`、NixOS モジュールは [Cajonera のインストール](docs/install.md#nix-flake) を見てください。Cajonera は nixpkgs にありません。

<details>
<summary><b>macOS（試験的）</b></summary>

macOS 対応は Apple Silicon (`aarch64`) と Intel (`x86_64`) で試験的なものです。Metal で描画し、ネイティブの `⌘` ショートカットを使います。内蔵のごみ箱表示は `~/.Trash` を読み取ります。フルディスクアクセスのためのプライバシー設定への直接リンクと、代わりに Finder を使う手段も用意しています。Cajonera は Finder で項目を表示し、ターミナルを開き、外部ボリュームを閲覧できます。

[ダウンロード](#ダウンロード)からお使いの Mac 用の ZIP を入手し、開いて `Cajonera.app` を `~/Applications` に移動します。Apple はこのアプリを確認していないため、初回は macOS にブロックされます。一度開こうとしてから、**システム設定 → プライバシーとセキュリティ**を開き、**このまま開く**を押してください。

ソースからビルドして ZIP を作成することもできます：

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

現在のユーザー用に `~/Applications` へインストールします。インストーラーは、デフォルトのファイルマネージャーを変更する前に確認します（`[y/N]`、既定は「いいえ」）。自動でバックアップを作成し、Finder をきれいに元に戻せます：

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

バンドルには暫定的なアドホック署名しかなく、Developer ID 署名も公証もありません。アプリは自動更新されません。バージョンごとに新しい ZIP をダウンロードしてください。

</details>

<details>
<summary><b>ソースからビルド</b></summary>

[rustup](https://rustup.rs/)（リポジトリは Rust **1.100.1** に固定）と Git が必要です。Linux では `libxkbcommon`、`wayland`、動作する Vulkan ドライバーも必要です。PATH に `ffprobe` と `pdfinfo` があると、「プロパティ」にメディアと PDF の詳細が追加で表示されます。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux、~/.local にインストール
```

Windows x64 の実行ファイルは `target\release\cajonera.exe` です。パッケージの作成方法は[パッケージング](packaging/README.md)を参照してください。

</details>

<details>
<summary><b>AI でインストール</b></summary>

Linux でソースからインストールするには、ターミナルを使えるエージェントに次のブロックを貼り付けてください。

```text
次の公開リポジトリから、私の Linux ユーザーに Cajonera をインストールしてください：
https://github.com/javicordero/cajonera (v0.15.0).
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

</details>

## ショートカット

| 操作 | キー |
| --- | --- |
| 新しいタブ / タブを閉じる | `Ctrl+T` / `Ctrl+W` |
| タブを左 / 右に移動 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新しいウィンドウ | `Ctrl+N` |
| 右 / 下に分割 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1、左右 2、上下 2、3、4 ペイン | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| ペイン 1–4 に移動 / ペインを閉じる | `Alt+1…4` / `Alt+Shift+W` |
| PC 全体を検索 | `Ctrl+P` |
| 操作を検索して実行 | `Ctrl+J` |
| 場所を編集 / 検索 | `Ctrl+L` / `Ctrl+F` |
| サブフォルダーを検索 | `Ctrl+Shift+F` |
| 隠しファイル | `Ctrl+H` |
| クイックプレビュー | `スペース` |
| 元に戻す / やり直し | `Ctrl+Z` / `Ctrl+Shift+Z` |
| プレビュー / プロパティ | `F11` / `Alt+Enter` |
| ここでターミナルを開く / 設定 | `F4` / `Ctrl+,` |

[すべてのショートカット](docs/shortcuts.md)。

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

## ドキュメントとプライバシー

Cajonera にはアカウントもテレメトリもありません。設定、セッション、サムネイルはお使いのコンピューターに保存され、削除したファイルはシステムのごみ箱に入ります。`Ctrl+P` はファイル名とフォルダー名のインデックスをローカルに保持しますが、中身は保存しません。よく開く項目もローカルに記録して先に表示します。設定でオフにしたり消去したりできます。

[インストール](docs/install.md) · [ビルド](docs/build.md) · [機能](docs/features.md) · [アーキテクチャ](docs/architecture.md) · [デザイン](docs/design.md) · [パフォーマンス](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT ライセンス](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
