<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>每個資料夾，各歸其屜。</strong></p>

<p align="center">適用於 Linux、Windows 和 macOS 的原生檔案管理員 · 早期開發階段 (Pre-alpha) · <em>My PC, My Software</em> 的第 004 號專案</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>喜歡 Cajonera 嗎？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="在 Ko-fi 上支持開發" src="https://img.shields.io/badge/%E5%9C%A8%20Ko--fi%20%E4%B8%8A%E6%94%AF%E6%8C%81%E9%96%8B%E7%99%BC-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#特色">特色</a> ·
  <a href="#個人化">個人化</a> ·
  <a href="#my-pc-my-software">專案介紹</a> ·
  <a href="#下載-cajonera-073">下載</a> ·
  <a href="#效能">效能</a> ·
  <a href="#使用-ai-安裝">使用 AI 安裝</a> ·
  <a href="#手動安裝">手動安裝</a> ·
  <a href="#快速鍵">快速鍵</a>
</p>

**狀態：** v0.8.0 新增了依面板顯示的分頁列、附引導線的分割停靠、跨視窗拖曳分頁（`Ctrl+N`）以及網路目錄清單修正。歡迎[提出 issue](https://github.com/javicordero/cajonera/issues/new)，或在 [X](https://x.com/javicordero_dev) 上與我聯絡。

[![Cajonera 實際操作：露出內容的資料夾、層層展開的拖曳、四個窗格，以及丟進垃圾桶的紙團](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[下載有聲影片](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## 特色

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="將一張相片拖過四層依序展開的資料夾，一氣呵成地放進最後開啟的那一個"><br><b>在資料夾及其子資料夾之間移動檔案</b><br>將檔案停在資料夾上，其子資料夾就會層層展開。一個動作即可放到任何位置。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="將三個資料夾中的海報、文件和媒體收集到抽屜，取出一個，再把其餘的移動到第四個資料夾"><br><b>抽屜</b><br>從多個資料夾收集檔案，再一起複製或移動到同一個地方。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="游標經過時，資料夾露出其中的相片"><br><b>看得見內容的資料夾</b><br>游標移過去，裡面的檔案就會探出頭來。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="框選三張相片，並疊成一疊拖入資料夾"><br><b>整疊拖曳檔案</b><br>選取多個檔案，一次全部移動。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="將視窗分割為最多四個窗格，並在窗格之間拖曳相片"><br><b>多個窗格</b><br>單一、左右兩個、上下兩個、三個或四個。在窗格之間拖曳檔案，並儲存您的版面配置。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="資料夾切換到相片檢視，捲動瀏覽三年的相片，再跳回某個月份"><br><b>相片檢視</b><br>圖片不裁切，並可透過時間軸跳到任何月份或年份。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="清理安全的快取，然後在「大型項目」中選取一個大型下載項目"><br><b>釋放空間</b><br>清除安全的快取，並在刪除前檢查最占空間的項目。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="一份文件被揉成紙團並丟進垃圾桶"><br><b>丟進資源回收筒</b><br>把檔案揉成一團，投籃得分：荒唐又痛快。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="「下載」資料夾中的圖示放大，顯示每個檔案的頁面、封面或畫面"><br><b>一眼認出每個檔案</b><br>直接看到其中的頁面、封面或畫面，或顯示其類型圖示。</td>
  </tr>
</table>

- **首頁**：新分頁會顯示已釘選的檔案和資料夾、我的最愛、版面配置、最近使用的項目和磁碟，並可透過輸入欄前往任何資料夾。
- **依類別搜尋**：不需索引，支援縮圖和鍵盤導覽；可搜尋目前的資料夾或子資料夾。
- **可搜尋的右鍵選單**：按右鍵後直接輸入即可尋找動作，並可將最常用的動作釘選到頂端。
- **網頁書籤**：在資料夾旁以收藏集保存連結。
- **已連線的裝置**：透過 KDE Connect 傳送檔案，並在可用時瀏覽已配對的 SFTP 裝置。
- **網路位置**：從側邊欄開啟系統中現有的網路掛載和 Windows 記住的連線；Cajonera 不會探索伺服器或建立連線。
- **檢視**：詳細資料、清單、圖示和欄位，依種類分組、資料夾大小、分頁和預覽（`F11`）。每個資料夾都可以記住自己的檢視和排序，並套用到其中的資料夾（`Ctrl+Shift+S`）。
- **更多實用細節**：在「內容」中查看檔案格式，使用路徑列自動完成，並自訂資料夾圖示和顏色。
- **自訂工具列**：按一下滑鼠右鍵即可選擇動作、順序以及哪些顯示文字。
- **安全的作業**：衝突處理、進度、取消，以及可還原的資源回收筒。
- **融入您的桌面**：深色、淺色或跟隨系統的佈景主題，支援英文、西班牙文、法文、德文、義大利文、巴西葡萄牙文、簡體中文、繁體中文、日文和韓文。

## 個人化

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="在「設定」中將 Cajonera 從深色切換到淺色再到深灰色，然後在色輪上選擇強調色和背景色調，加入背景圖片並降低視窗不透明度"><br><b>打造您的風格</b><br>選擇淺色、深色或深灰色佈景主題，挑選強調色和背景色調，加入背景圖片並調整視窗不透明度，全程即時預覽。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="在內容視窗中自訂側邊欄：顯示標籤，將裝置拖到底部面板，在色輪上選擇圖示和顏色，並開啟區段分隔線"><br><b>隨心自訂的側邊欄</b><br>在頂部和底部面板中排列區段，選擇圖示和顏色，顯示標籤和最近使用的項目，並設定密度。</td>
  </tr>
</table>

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

## 下載 Cajonera 0.8.0

Linux 需要 glibc 2.35 或更新版本（Ubuntu 22.04 或更新版本）。Windows 安裝程式僅為目前的使用者安裝且未經簽署，因此 SmartScreen 可能會發出警告。

| 平台 | 直接下載 |
| --- | --- |
| Windows x64 | [安裝程式 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [套件 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [套件 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [個別使用者安裝 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (實驗性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (實驗性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [版本資訊](docs/release-notes-0.8.0.md)

仍需在實際的 KDE Plasma 桌面和更多 Windows 電腦上測試：任何回報都有幫助。

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#下載-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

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

## 效能

Cajonera 以 Rust 撰寫，採用 [Rune](https://github.com/anomalyco/rune)，沒有內嵌瀏覽器。大型資料夾會以串流方式載入，檢視只繪製可見的內容。

**Windows 11 · 桌上型電腦 · Ryzen 7 7800X3D · RTX 4080 SUPER**

| 指標 | 結果 |
| :--- | ---: |
| 第一個畫面（中位數，6 次啟動） | **0.23 秒** |
| 閒置時的記憶體 | **115 MiB** |
| 包含 10,000 個項目時的記憶體 | **121 MiB** |
| 閒置時的 CPU | 單一核心的 **0.1%** |

以上是在高速電腦上的示範場景，並非真實的資料夾；參考用筆記型電腦（HP Pavilion 15）尚未測量。[方法和詳細資料](docs/performance.md)。

## 使用 AI 安裝

若要在 Linux 上從原始碼安裝，請將以下內容貼到可存取終端機的 AI 代理程式。

```text
請從以下公開儲存庫為我的 Linux 使用者安裝 Cajonera：
https://github.com/javicordero/cajonera (v0.8.0).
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

## 手動安裝

[下載](#下載-cajonera-073) Linux 套件後，執行適用於您發行版的命令。`.rpm` 未經簽署：

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

自行建置：

您需要 [rustup](https://rustup.rs/)（儲存庫固定使用 Rust **1.100.1**）、Git，在 Linux 上還需要 `libxkbcommon`、`wayland` 和可用的 Vulkan 驅動程式。如果 PATH 中有 `ffprobe` 和 `pdfinfo`，「內容」會顯示更多媒體和 PDF 詳細資料。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux，安裝到 ~/.local
```

在 Windows x64 上，執行檔為 `target\release\cajonera.exe`。若要建置套件，請參閱[封裝](packaging/README.md)。

## 快速鍵

| 動作 | 按鍵 |
| --- | --- |
| 新增分頁 / 關閉分頁 | `Ctrl+T` / `Ctrl+W` |
| 向左 / 向右移動分頁 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新增視窗 | `Ctrl+N` |
| 向右 / 向下分割 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1 個、左右 2 個、上下 2 個、3 個或 4 個窗格 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 切換到窗格 1–4 / 關閉窗格 | `Alt+1…4` / `Alt+Shift+W` |
| 編輯位置 / 搜尋 | `Ctrl+L` / `Ctrl+F` |
| 搜尋子資料夾 | `Ctrl+Shift+F` |
| 隱藏檔 | `Ctrl+H` |
| 預覽 / 內容 | `F11` / `Alt+Enter` |
| 在這裡開啟終端機 / 設定 | `F4` / `Ctrl+,` |

[所有快速鍵](docs/shortcuts.md).

## 文件和隱私權

Cajonera 沒有帳戶，也沒有遙測。設定、工作階段和縮圖都保留在您的電腦上，刪除的檔案會移到系統的資源回收筒，搜尋不保留索引。

[安裝](docs/install.md) · [建置](docs/build.md) · [功能](docs/features.md) · [架構](docs/architecture.md) · [設計](docs/design.md) · [效能](docs/performance.md) · [MIT 授權條款](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
