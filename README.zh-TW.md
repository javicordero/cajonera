<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">適用於 Linux、Windows 和 macOS 的原生檔案管理員 · 早期開發階段 (Pre-alpha) · <em>My PC, My Software</em> 的第 004 號專案</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Linux · 0.15.0" src="https://img.shields.io/badge/Linux-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Windows x64 · 0.15.0" src="https://img.shields.io/badge/Windows_x64-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>喜歡 Cajonera 嗎？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="在 Ko-fi 上支持開發" src="https://img.shields.io/badge/%E5%9C%A8%20Ko--fi%20%E4%B8%8A%E6%94%AF%E6%8C%81%E9%96%8B%E7%99%BC-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#功能">功能</a> ·
  <a href="#效能">效能</a> ·
  <a href="#個人化">個人化</a> ·
  <a href="#下載">下載</a> ·
  <a href="#安裝">安裝</a> ·
  <a href="#快速鍵">快速鍵</a> ·
  <a href="#my-pc-my-software">專案介紹</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera 實際操作：收進抽屜的檔案、拖成分割窗格的分頁、露出內容的資料夾、六種佈景主題，以及丟進資源回收筒的紙團"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ 觀看有聲影片</b></a> · 2:06 · 1080p60 · 30 MB</p>

**狀態**： v0.15.0 是早期開發版（pre-alpha）。可從側邊欄新增的雲端區塊掛載 rclone 遠端空間，以 CipherNest 機密資料夾保護檔案，在 Linux 上支援 KDE/KIO 服務選單，並提供更多排序與資料夾自訂功能。歡迎[提出 issue](https://github.com/javicordero/cajonera/issues/new)，或在 [X](https://x.com/javicordero_dev) 上與我聯絡。

## 功能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="把「一月」、「人像」和「設計」裡的檔案放進抽屜，再一起複製到「精選」"><br><b>抽屜</b><br>從不同資料夾收集檔案，抽屜開著也能繼續瀏覽，最後一起複製或移動到同一個地方。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="把分頁拖到旁邊、下方和上方，組成四個窗格，並按住 Ctrl 複製其中一個"><br><b>分頁變窗格</b><br>把分頁拖到任一邊緣就會停靠在那裡，最多四個窗格，各有自己的分頁。按住 <code>Ctrl</code> 則是複製。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="把相片停在資料夾上：子資料夾一層層打開，直到放進往下第三層"><br><b>層層展開的資料夾</b><br>將檔案停在資料夾上，子資料夾就會依序打開。拖一次就能放到任何深度。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="在「設計」資料夾按 Ctrl+P，輸入 Luna 找到收在「封存／八月」的相片並直接跳過去"><br><b>按 <code>Ctrl+P</code> 搜尋整台電腦</b><br>不管您在哪裡，都能找到電腦上任何位置的檔案和資料夾，直接帶您過去。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="按 Ctrl+J 開啟命令面板：輸入 split r 分割視窗，輸入 photos 切換檢視"><br><b>按 <code>Ctrl+J</code> 執行任何動作</b><br>輸入您想做的事，例如分割窗格、依大小排序或新增資料夾，然後按 <code>Enter</code>。旁邊也會顯示對應的快速鍵。</td>
  </tr>
</table>

## 效能

Cajonera 以 Rust 撰寫，採用 [Rune](https://github.com/anomalyco/rune)，沒有內嵌瀏覽器。大型資料夾以串流方式載入，檢視只繪製可見內容，快取與背景行程也會在閒置時立即釋放記憶體。

**視窗出現所需時間**。不到 50 ms，無論資料夾是空的還是有一百萬個檔案。

<p align="center"><img src="docs/assets/performance/window-zh-TW.webp" width="100%" alt="視窗出現所需時間。空資料夾：Cajonera 40 ms，RustyFiles 53 ms，Arke 165 ms，檔案總管 357 ms。1,000 個檔案：Cajonera 44 ms，RustyFiles 59 ms，Arke 167 ms，檔案總管 375 ms。10,000 個檔案：Cajonera 44 ms，RustyFiles 57 ms，Arke 168 ms，檔案總管 398 ms。100,000 個檔案：Cajonera 46 ms，RustyFiles 54 ms，Arke 171 ms，檔案總管 615 ms。1,000,000 個檔案：Cajonera 42 ms，RustyFiles 61 ms，Arke 173 ms，檔案總管 2,692 ms。2,000 張照片：Cajonera 40 ms，RustyFiles 62 ms，Arke 167 ms，檔案總管 428 ms"></p>

**移動、刪除和複製所需時間**。移動 20,000 個檔案只需 4.02 s，檔案總管需要 70.06 s。在刪除和移到資源回收筒時，Cajonera 也排名第一。使用尚未發布的開發中引擎，複製 10,001 個和 20,011 個小檔案時也排名第一（初步結果）。

<p align="center"><img src="docs/assets/performance/file-operations-zh-TW.webp" width="100%" alt="移動、刪除和複製所需時間。移動 20,000 個空檔案：Cajonera 4.02 s，RustyFiles 8.95 s，Arke 14.63 s，檔案總管 70.06 s。永久刪除 20,011 個檔案：Cajonera 0.66 s，Arke 0.77 s，RustyFiles 0.88 s，檔案總管 7.46 s。將 20,011 個檔案移到資源回收筒：Cajonera 0.24 s，RustyFiles 0.25 s，Arke 0.35 s，檔案總管 3.02 s。複製一個 2 GB 檔案*：RustyFiles 0.43 s，Cajonera 0.45 s，檔案總管 0.48 s，Arke 無法比較。複製 10,001 個小檔案*：Cajonera 1.29 s，RustyFiles 1.43 s，檔案總管 18.98 s，Arke 無法比較。複製 20,011 個小檔案*：Cajonera 2.72 s，RustyFiles 3.10 s，Arke 3.57 s，檔案總管 43.69 s"></p>

**解壓縮和列出檔案所需時間**。解壓縮含 10,019 個檔案的 ZIP 只需 1.28 s，檔案總管需要 28.62 s。解壓縮 7z 時 Cajonera 也排名第一，列出一百萬個檔案只需半秒。使用開發中的引擎，列出並排序 100,000 個檔案需要 29.1 ms，同樣領先（初步結果）。

<p align="center"><img src="docs/assets/performance/archives-zh-TW.webp" width="100%" alt="解壓縮和列出檔案所需時間。解壓縮含 10,019 個檔案的 ZIP：Cajonera 1.28 s，RustyFiles 1.62 s，Arke 7.11 s，檔案總管 28.62 s。解壓縮含 10,000 個檔案的 7z：Cajonera 2.03 s，RustyFiles 2.24 s。列出並排序 100,000 個檔案*：Cajonera 29.1 ms，RustyFiles 34.1 ms，Arke 51.7 ms。列出並排序 1,000,000 個檔案：Cajonera 521 ms，RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe SSD · 開啟 Microsoft Defender

圖表為部分測試。[方法和詳細資料](docs/performance.md)。 \* [引擎的變化和限制](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary)。

### 更多功能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="像資料夾一樣開啟 Cats.7z，在 Cajonera 視窗中選擇 Picks 解壓縮，再將 Portraits 資料夾壓縮為 RAR"><br><b>內建於檔案管理員的壓縮工具</b><br>像一般資料夾一樣開啟 ZIP、7z、RAR 和 TAR，解壓縮到任何位置，並可壓縮為六種格式。不必安裝其他程式。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="在 Cats.7z 中選擇兩張照片並單獨解壓縮"><br><b>只取出需要的檔案</b><br>進入壓縮檔，選擇幾個檔案，只解壓縮這些檔案。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="將 Portraits 資料夾以自訂名稱、7z 格式和最高等級壓縮"><br><b>照你的方式壓縮</b><br>選擇名稱、格式和等級：快速、標準或最大。壓縮時會使用除一個以外的所有處理器核心。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="把分頁拖出視窗變成新視窗，再拖回去"><br><b>跨視窗的分頁</b><br>拖出去就會在獨立視窗開啟，想拖回來隨時都行。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="三張相片疊成一疊拖曳，放下前先切換分頁"><br><b>整疊拖曳檔案</b><br>一次移動多個檔案，不用放開就能切換分頁。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="游標經過時，資料夾露出裡面的相片"><br><b>看得見內容的資料夾</b><br>游標移到資料夾上，裡面的檔案就會探出頭來，不必打開。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="按空白鍵依序快速預覽一張相片和一個文字檔"><br><b>快速預覽</b><br>按 <code>空白鍵</code> 看相片或讀文字檔，再按一次關閉。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="在預覽中選取並複製筆記裡的一句話，然後放大一張相片並拖曳瀏覽"><br><b>不必開啟檔案，就能複製文字、放大相片並拖曳瀏覽</b><br>按 <code>空白鍵</code>，選取需要的內容並複製。看相片時，用 <code>Ctrl</code> + 滾輪放大，拖曳即可移動。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="快速預覽依序顯示帶語法著色與行號的 Rust 程式碼、固定表頭並可切換純文字的 CSV 表格、可摺疊的 JSON 樹狀結構與無效 JSON 的錯誤提示"><br><b>在預覽中直接查看程式碼、CSV 表格、JSON 樹並播放影音</b><br>程式碼附帶語法著色與行號，CSV 與 TSV 以表格瀏覽，JSON 以可摺疊樹狀呈現並標示錯誤，亦可在快速預覽中播放音訊與視訊。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="相片檢視中的全景、直式和正方形圖片，依月份捲動瀏覽"><br><b>相片檢視</b><br>每張圖片完整顯示、不裁切，還能用時間軸跳到任何月份。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="圖示放大，顯示 PDF 封面、試算表、相片、影片畫面和書籍封面"><br><b>一眼認出每個檔案</b><br>直接看到裡面的頁面、封面或畫面，或顯示類型圖示。<code>Ctrl</code> + 滾輪調整大小。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="「釋放空間」找到同一張相片的兩個複本並選取其中一個"><br><b>釋放空間</b><br>清除安全的快取，檢查最占空間的檔案，找出重複檔案。一定會保留一份。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="一張草圖揉成紙團，碰到籃框後掉進資源回收筒"><br><b>丟進資源回收筒</b><br>把檔案揉成一團，投籃得分。荒唐又痛快。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="USB Drive 中斷連線時複製暫停，在工作中心與狀態列等待，重新連線後自動繼續並完成"><br><b>會等待的複製</b><br>複製途中磁碟或網路共用中斷連線時，作業會暫停而不會逐檔失敗，同一磁碟重新連線後自動繼續。</td>
  </tr>
</table>

## 個人化

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="同一個視窗依序呈現紫色、淺粉紅、綠色、淺藍、淺蜜桃色和午夜藍"><br><b>您的配色</b><br>深色、淺色或灰色，搭配您的強調色、背景色調、背景圖片和不透明度。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="用「在此記住」讓一個資料夾維持相片檢視，另一個維持清單"><br><b>每個資料夾有自己的檢視</b><br>這裡看相片，那裡看清單。它會記住檢視和排序，也能套用到裡面的資料夾。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="把資料夾釘選到首頁，並重新顯示隱藏的區塊"><br><b>屬於您的首頁</b><br>每個新分頁都有釘選項目、我的最愛、版面配置、最近使用、磁碟和標籤。每個區塊都能移動或隱藏。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="在右鍵選單中輸入尋找「放入抽屜」，並把它釘選到頂端"><br><b>可搜尋的選單</b><br>按右鍵，直接輸入找動作，並釘選最常用的那些。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="把「分享」按鈕拖到工具列上"><br><b>自訂工具列</b><br>決定放哪些按鈕、順序，以及哪些顯示文字。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="把搜尋整台電腦的快速鍵從 Ctrl+P 改成 Ctrl+K"><br><b>自訂快速鍵</b><br>在「設定」裡修改每個動作的按鍵。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="一個塗成粉紅色的資料夾、一個以貓當圖示的資料夾和一個有標籤的檔案"><br><b>顏色、圖示和標籤</b><br>幫資料夾上色、用圖片當圖示、替檔案加標籤。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="側邊欄區段圖示在色輪上從紫色變成橘色"><br><b>隨心自訂的側邊欄</b><br>把區段排進兩個面板，選擇圖示、顏色和密度。</td>
  </tr>
</table>

## 還有更多

**瀏覽與尋找**

- **四種檢視**：詳細資料、清單、圖示和欄位，可顯示資料夾大小和隱藏檔（`Ctrl+H`）。
- **篩選**：依類型、日期和大小篩選，常用的條件可以儲存起來。
- **在資料夾中搜尋**：邊打邊找，可包含或不包含子資料夾（`Ctrl+Shift+F`）。
- **預覽面板**：所選檔案的圖片、文字和詳細資料（`F11`）。
- **儲存的版面配置**：需要時隨時打開您那一組窗格和資料夾。
- **工作階段**：重新開啟時保留原本的分頁和窗格。`Ctrl+Alt+W` 可找回關掉的分頁。
- **網頁書籤**：在資料夾旁以收藏集保存連結。

**處理檔案**

- **復原與重做**：`Ctrl+Z` 和 `Ctrl+Shift+Z`，還有歷程記錄（`Ctrl+Alt+Z`）。
- **複製不失控**：顯示進度、可以取消，每個衝突都由您決定：略過、重新命名、兩者都保留、合併或取代。
- **貼上圖片**：按 `Ctrl+V` 將螢幕截圖或複製的圖片以 PNG 格式儲存到目前的資料夾。
- **壓縮檔**：將 `.zip`、`.tar`、`.tar.gz`、`.tar.xz`、`.tar.zst`、`.7z`、`.rar`（在有 `bsdtar` 時也支援 `.iso`）當作唯讀資料夾瀏覽，直接開啟其中的檔案，透過應用程式內的資料夾選擇器安全解壓縮，並可平行壓縮為 ZIP、tar.gz、tar.xz、tar.zst、7z 與 RAR。
- **資源回收筒**：查看裡面有什麼，並還原。
- **內容**：磁碟大小、權限，相片、影片和 PDF 的詳細資料，以及 SHA-256。

**您的電腦和其他裝置**

- **磁碟機**：可用空間一目了然。在 Linux 上可從側邊欄掛載和退出。
- **網路**：開啟系統中已掛載的網路資料夾（SMB、NFS、SSHFS、WebDAV）以及 Windows 記住的連線。在 Windows 和 Linux 上，也可以連線到 SMB、WebDAV 和 SFTP 伺服器，並在你要求時尋找 SMB 伺服器。
- **手機**：在 Linux 上透過 KDE Connect 傳送檔案，並瀏覽已配對的裝置。
- **您的系統**：用任何應用程式開啟、在資料夾裡開啟終端機（`F4`），想要的話還能把 Cajonera 設為預設檔案管理員。
- **十種語言**：英文、西班牙文、法文、德文、義大利文、巴西葡萄牙文、簡體中文、繁體中文、日文和韓文。

## 下載

**Cajonera 0.15.0**

Linux 需要 glibc 2.35 或更新版本（Ubuntu 22.04 或更新版本）。Windows 安裝程式僅為目前的使用者安裝且未經簽署，因此 SmartScreen 可能會發出警告。正在申請 SignPath Foundation 的免費簽章：[Code signing policy](docs/code-signing-policy.md)（英文）。

| 平台 | 直接下載 |
| --- | --- |
| Windows x64 | [安裝程式 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [套件 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera_0.15.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [套件 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera-0.15.0-1.x86_64.rpm) |
| Linux x86_64 | [個別使用者安裝 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.AppImage) |
| macOS · Apple Silicon (實驗性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-arm64.zip) |
| macOS · Intel (實驗性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-x86_64.zip) |

Windows 免安裝版 ZIP 可解壓縮到任何可寫入的資料夾。把 `portable.txt` 留在執行檔旁，設定、狀態和快取就會存在 `data/`；刪掉它則改回使用 `%APPDATA%` 和 `%LOCALAPPDATA%`，資料不會搬移。更新時下載新的 ZIP，並保留 `data/`。

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.0/SHA256SUMS) · [版本資訊](docs/release-notes-0.15.0.md)

仍需在實際的 KDE Plasma 桌面和更多 Windows 電腦上測試：任何回報都有幫助。

## 安裝

在 Windows 上，開啟安裝程式即可。在 Linux 上，於下載的套件所在位置執行您發行版的命令（`.rpm` 未經簽署）：

```sh
sudo apt install ./cajonera_0.15.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.0-1.x86_64.rpm      # openSUSE
```

在 NixOS 上，或在已啟用 Nix flakes 的其他 Linux 上：

```sh
nix run github:javicordero/cajonera
```

`nix build`、`nix develop` 與 NixOS 模組見 [安裝 Cajonera](docs/install.md#nix-flake)。Cajonera 尚未收入 nixpkgs。

<details>
<summary><b>macOS（實驗性）</b></summary>

macOS 支援仍屬實驗性質，適用於 Apple Silicon (`aarch64`) 和 Intel (`x86_64`)。使用 Metal 繪圖和原生 `⌘` 快速鍵。內建的資源回收筒檢視會讀取 `~/.Trash`，也提供直達隱私權設定中「完全取用磁碟」的捷徑，並可改用 Finder。Cajonera 可以在 Finder 中顯示項目、開啟終端機和瀏覽外接卷宗。

從[下載](#下載)區取得適合您 Mac 的 ZIP，打開後把 `Cajonera.app` 移到 `~/Applications`。Apple 沒有檢查過這個 App，所以 macOS 第一次會擋下它：嘗試打開後，前往**系統設定 → 隱私權與安全性**，按**強制打開**。

您也可以從原始碼建置 App 並打包 ZIP：

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

為目前的使用者安裝到 `~/Applications`。安裝指令稿在變更預設檔案管理程式前會先詢問，`[y/N]` 預設為「否」；它會自動備份，也能乾淨地還原 Finder：

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

這個套件只有暫時的 ad-hoc 簽章：沒有 Developer ID 簽章，也未經公證。App 不會自動更新：每個版本請下載新的 ZIP。

</details>

<details>
<summary><b>從原始碼建置</b></summary>

您需要 [rustup](https://rustup.rs/)（儲存庫固定使用 Rust **1.100.1**）、Git，在 Linux 上還需要 `libxkbcommon`、`wayland` 和可用的 Vulkan 驅動程式。如果 PATH 中有 `ffprobe` 和 `pdfinfo`，「內容」會顯示更多媒體和 PDF 詳細資料。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux，安裝到 ~/.local
```

在 Windows x64 上，執行檔為 `target\release\cajonera.exe`。若要建置套件，請參閱[封裝](packaging/README.md)。

</details>

<details>
<summary><b>使用 AI 安裝</b></summary>

若要在 Linux 上從原始碼安裝，請將以下內容貼到可存取終端機的 AI 代理程式。

```text
請從以下公開儲存庫為我的 Linux 使用者安裝 Cajonera：
https://github.com/javicordero/cajonera (v0.15.0).
檢查 docs/install.md 中的需求：rustup 會依據 rust-toolchain.toml 選擇
Rust 1.100.1，Linux 需要 libxkbcommon、wayland 和可用的 Vulkan 驅動程式。
請使用乾淨的複本，不要使用 sudo。
在儲存庫根目錄中執行，任何步驟失敗即停止：
cargo build --release --locked -p cajonera
./packaging/install.sh
檢查執行檔和桌面項目：
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
告訴我如何開啟它，或是還缺少什麼。
```

</details>

## 快速鍵

| 動作 | 按鍵 |
| --- | --- |
| 新增分頁 / 關閉分頁 | `Ctrl+T` / `Ctrl+W` |
| 向左 / 向右移動分頁 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新增視窗 | `Ctrl+N` |
| 向右 / 向下分割 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1 個、左右 2 個、上下 2 個、3 個或 4 個窗格 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 切換到窗格 1–4 / 關閉窗格 | `Alt+1…4` / `Alt+Shift+W` |
| 搜尋整台電腦 | `Ctrl+P` |
| 尋找並執行任何動作 | `Ctrl+J` |
| 編輯位置 / 搜尋 | `Ctrl+L` / `Ctrl+F` |
| 搜尋子資料夾 | `Ctrl+Shift+F` |
| 隱藏檔 | `Ctrl+H` |
| 快速預覽 | `空白鍵` |
| 復原 / 重做 | `Ctrl+Z` / `Ctrl+Shift+Z` |
| 預覽 / 內容 | `F11` / `Alt+Enter` |
| 在這裡開啟終端機 / 設定 | `F4` / `Ctrl+,` |

[所有快速鍵](docs/shortcuts.md)。

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software：一台老式電腦在螢幕上輸入 4 8 15 16 23 42"></a></p>

Cajonera 是 **My PC, My Software** 的第 **004** 號專案。

其他專案：

- **#001** [Capturador](https://github.com/javicordero/capturador): 批次螢幕擷取。
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): 在您輸入時建議命令的終端機。
- **#003** [Marco](https://github.com/javicordero/marco): 可從相片中複製文字的圖片檢視器。

故事是這樣的：

我一直想做點什麼，卻無法決定做什麼。後來我想：為什麼不全都做呢？

我從一個最精簡的 Arch Linux 系統開始，逐一開發自己需要的每個應用程式。

[探索 My PC, My Software →](https://mypcmysoftware.com/en/)

## 文件和隱私權

Cajonera 沒有帳戶，也沒有遙測。設定、工作階段和縮圖都保留在您的電腦上，刪除的檔案會移到系統的資源回收筒。`Ctrl+P` 會在本機保存檔案和資料夾名稱的索引，絕不包含檔案內容。它也會在本機記住您最常開啟的項目，以便優先顯示；您可以在設定中關閉或清除。

[安裝](docs/install.md) · [建置](docs/build.md) · [功能](docs/features.md) · [架構](docs/architecture.md) · [設計](docs/design.md) · [效能](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT 授權條款](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
