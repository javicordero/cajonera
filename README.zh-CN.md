<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">适用于 Linux、Windows 和 macOS 的原生文件管理器 · 预览阶段 (Pre-alpha) · <em>My PC, My Software</em> 的第 004 号项目</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Linux · 0.15.0" src="https://img.shields.io/badge/Linux-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Windows x64 · 0.15.0" src="https://img.shields.io/badge/Windows_x64-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>喜欢 Cajonera 吗？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="在 Ko-fi 上支持开发" src="https://img.shields.io/badge/%E5%9C%A8%20Ko--fi%20%E4%B8%8A%E6%94%AF%E6%8C%81%E5%BC%80%E5%8F%91-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <b>简体中文</b> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#功能">功能</a> ·
  <a href="#性能">性能</a> ·
  <a href="#个性化">个性化</a> ·
  <a href="#下载">下载</a> ·
  <a href="#安装">安装</a> ·
  <a href="#快捷键">快捷键</a> ·
  <a href="#my-pc-my-software">项目介绍</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera 演示：收集到抽屉里的文件、拖成分栏窗格的标签页、露出内容的文件夹、六种主题，以及投进回收站的纸团"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ 观看有声视频</b></a> · 2:06 · 1080p60 · 30 MB</p>

**状态**： v0.15.0 是预览版（pre-alpha）。可通过侧边栏新增的云端分区挂载 rclone 远程存储，使用 CipherNest 加密文件夹保护文件，在 Linux 上支持 KDE/KIO 服务菜单，并提供更丰富的排序与文件夹自定义选项。欢迎[提交 issue](https://github.com/javicordero/cajonera/issues/new)，或在 [X](https://x.com/javicordero_dev) 上联系我。

## 功能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="把“一月”“人像”和“设计”中的文件放进抽屉，再一起复制到“精选”"><br><b>抽屉</b><br>从不同文件夹收集文件，抽屉开着也能继续浏览，最后一起复制或移动到同一处。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="把标签页拖到侧边、下方和上方，组成四个窗格，并按住 Ctrl 复制其中一个"><br><b>标签页变窗格</b><br>把标签页拖到任意边缘即可停靠，最多四个窗格，各有自己的标签页。按住 <code>Ctrl</code> 则是复制。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="把照片悬停在文件夹上：子文件夹逐层打开，直到放进往下第三层"><br><b>级联文件夹</b><br>将文件悬停在文件夹上，子文件夹会依次打开。一次拖动就能放到任意深处。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="在“设计”文件夹中按 Ctrl+P，输入 Luna 找到存放在“归档/八月”中的照片并跳转过去"><br><b>按 <code>Ctrl+P</code> 搜索整台电脑</b><br>无论身在何处，都能找到电脑上任意位置的文件和文件夹，并直接带您过去。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="按 Ctrl+J 打开命令面板：输入 split r 拆分窗口，输入 photos 切换视图"><br><b>按 <code>Ctrl+J</code> 执行任何操作</b><br>输入您想做的事，例如拆分窗格、按大小排序或新建文件夹，然后按 <code>Enter</code>。旁边还会显示对应的快捷键。</td>
  </tr>
</table>

## 性能

Cajonera 使用 Rust 编写，基于 [Rune](https://github.com/anomalyco/rune)，没有内嵌浏览器。大型文件夹以流式方式加载，视图只绘制可见内容，缓存和后台进程会在空闲时立即释放内存。

**窗口出现所需时间**。不到 50 ms，无论文件夹是空的还是有一百万个文件。

<p align="center"><img src="docs/assets/performance/window-zh-CN.webp" width="100%" alt="窗口出现所需时间。空文件夹：Cajonera 40 ms，RustyFiles 53 ms，Arke 165 ms，文件资源管理器 357 ms。1,000 个文件：Cajonera 44 ms，RustyFiles 59 ms，Arke 167 ms，文件资源管理器 375 ms。10,000 个文件：Cajonera 44 ms，RustyFiles 57 ms，Arke 168 ms，文件资源管理器 398 ms。100,000 个文件：Cajonera 46 ms，RustyFiles 54 ms，Arke 171 ms，文件资源管理器 615 ms。1,000,000 个文件：Cajonera 42 ms，RustyFiles 61 ms，Arke 173 ms，文件资源管理器 2,692 ms。2,000 张照片：Cajonera 40 ms，RustyFiles 62 ms，Arke 167 ms，文件资源管理器 428 ms"></p>

**移动、删除和复制所需时间**。移动 20,000 个文件只需 4.02 s，文件资源管理器需要 70.06 s。在删除和移到回收站时，Cajonera 也排名第一。使用尚未发布的开发中引擎，复制 10,001 个和 20,011 个小文件时也排名第一（初步结果）。

<p align="center"><img src="docs/assets/performance/file-operations-zh-CN.webp" width="100%" alt="移动、删除和复制所需时间。移动 20,000 个空文件：Cajonera 4.02 s，RustyFiles 8.95 s，Arke 14.63 s，文件资源管理器 70.06 s。永久删除 20,011 个文件：Cajonera 0.66 s，Arke 0.77 s，RustyFiles 0.88 s，文件资源管理器 7.46 s。将 20,011 个文件移到回收站：Cajonera 0.24 s，RustyFiles 0.25 s，Arke 0.35 s，文件资源管理器 3.02 s。复制一个 2 GB 文件*：RustyFiles 0.43 s，Cajonera 0.45 s，文件资源管理器 0.48 s，Arke 无法比较。复制 10,001 个小文件*：Cajonera 1.29 s，RustyFiles 1.43 s，文件资源管理器 18.98 s，Arke 无法比较。复制 20,011 个小文件*：Cajonera 2.72 s，RustyFiles 3.10 s，Arke 3.57 s，文件资源管理器 43.69 s"></p>

**解压和列出文件所需时间**。解压含 10,019 个文件的 ZIP 只需 1.28 s，文件资源管理器需要 28.62 s。解压 7z 时 Cajonera 也排名第一，列出一百万个文件只需半秒。使用开发中的引擎，列出并排序 100,000 个文件需要 29.1 ms，同样领先（初步结果）。

<p align="center"><img src="docs/assets/performance/archives-zh-CN.webp" width="100%" alt="解压和列出文件所需时间。解压含 10,019 个文件的 ZIP：Cajonera 1.28 s，RustyFiles 1.62 s，Arke 7.11 s，文件资源管理器 28.62 s。解压含 10,000 个文件的 7z：Cajonera 2.03 s，RustyFiles 2.24 s。列出并排序 100,000 个文件*：Cajonera 29.1 ms，RustyFiles 34.1 ms，Arke 51.7 ms。列出并排序 1,000,000 个文件：Cajonera 521 ms，RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe SSD · 开启 Microsoft Defender

图表为部分测试。[方法和详情](docs/performance.md)。 \* [引擎的变化和局限](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary)。

### 更多功能

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="像文件夹一样打开 Cats.7z，在 Cajonera 窗口中选择 Picks 解压，再将 Portraits 文件夹压缩为 RAR"><br><b>内置于文件管理器的压缩工具</b><br>像普通文件夹一样打开 ZIP、7z、RAR 和 TAR，解压到任意位置，并可压缩为六种格式。无需安装其他程序。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="在 Cats.7z 中选择两张照片并单独解压"><br><b>只取出需要的文件</b><br>进入压缩包，选择几个文件，只解压这些文件。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="将 Portraits 文件夹以自定义名称、7z 格式和最高级别压缩"><br><b>按你的方式压缩</b><br>选择名称、格式和级别：快速、正常或最大。压缩时会使用除一个以外的所有处理器核心。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="把标签页拖出窗口变成新窗口，再拖回去"><br><b>跨窗口的标签页</b><br>拖出去就在独立窗口中打开，想拖回来随时可以。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="三张照片叠成一摞拖动，放下前先切换标签页"><br><b>成摞拖动文件</b><br>一次移动多个文件，不松手就能切换标签页。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="光标经过时，文件夹露出其中的照片"><br><b>看得见内容的文件夹</b><br>悬停在文件夹上，里面的文件就探出头来，无需打开。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="按空格键依次快速预览一张照片和一个文本文件"><br><b>快速预览</b><br>按 <code>空格</code> 查看照片或阅读文本文件，再按一次关闭。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="在预览中选中并复制笔记里的一句话，然后放大一张照片并拖动查看"><br><b>无需打开文件，即可复制文字、放大照片并拖动查看</b><br>按 <code>空格</code>，选中需要的内容并复制。查看照片时，用 <code>Ctrl</code> + 滚轮放大，拖动即可移动。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="快速预览依次展示带语法高亮和行号的 Rust 代码、固定表头且可切换纯文本的 CSV 表格、可折叠的 JSON 树以及无效 JSON 的错误提示"><br><b>在预览中直接查看代码、CSV 表格、JSON 树并播放音视频</b><br>代码带语法高亮和行号，CSV 与 TSV 以表格浏览，JSON 以可折叠树形展示并标出语法错误，还可在快速预览中播放音频和视频。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="照片视图中的全景、竖版和方形图片，按月份滚动浏览"><br><b>照片视图</b><br>每张图片完整显示、不裁剪，并可通过时间线跳到任意月份。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="图标放大，显示 PDF 封面、电子表格、照片、视频画面和图书封面"><br><b>一眼认出每个文件</b><br>直接看到其中的页面、封面或画面，或显示类型图标。<code>Ctrl</code> + 滚轮调整大小。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="“释放空间”找到同一张照片的两个副本并选中其中一个"><br><b>释放空间</b><br>清除安全缓存，检查占用最大的文件，查找重复文件。始终保留一份。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="一张草图揉成纸团，碰到篮筐后落进回收站"><br><b>投进回收站</b><br>把文件揉成一团，投篮命中。荒唐又痛快。</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="USB Drive 断开时复制暂停，在任务中心和状态栏等待，重新连接后自动继续并完成"><br><b>会等待的复制</b><br>复制途中磁盘或网络共享断开时，任务会暂停而不会逐个文件报错，同一磁盘重新连接后自动继续。</td>
  </tr>
</table>

## 个性化

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="同一个窗口依次呈现紫色、浅粉、绿色、浅蓝、浅桃色和午夜蓝"><br><b>您的配色</b><br>深色、浅色或灰色，搭配您的强调色、背景色调、背景图片和不透明度。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="用“在此记住”让一个文件夹保持照片视图，另一个保持列表"><br><b>每个文件夹有自己的视图</b><br>这里看照片，那里看列表。它会记住视图和排序，并可应用到其中的文件夹。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="把一个文件夹固定到主页，并重新显示隐藏的区块"><br><b>属于您的主页</b><br>每个新标签页都有固定项目、收藏夹、布局、最近使用、磁盘和标签。每个区块都可移动或隐藏。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="在右键菜单中输入查找“放入抽屉”，并把它固定到顶部"><br><b>可搜索的菜单</b><br>点击右键，直接输入查找操作，并固定最常用的那些。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="把“分享”按钮拖到工具栏上"><br><b>自定义工具栏</b><br>选择放哪些按钮、如何排序、哪些显示文字。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="把全电脑搜索的快捷键从 Ctrl+P 改为 Ctrl+K"><br><b>自定义快捷键</b><br>在“设置”中修改每个操作的按键。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="一个涂成粉色的文件夹、一个以猫为图标的文件夹和一个带标签的文件"><br><b>颜色、图标和标签</b><br>给文件夹上色，用图片做图标，给文件打标签。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="侧边栏分区图标在色轮上从紫色变为橙色"><br><b>随心定制的侧边栏</b><br>把分区排进两个面板，选择图标、颜色和密度。</td>
  </tr>
</table>

## 还有更多

**浏览和查找**

- **四种视图**：详细信息、列表、图标和分栏，可显示文件夹大小和隐藏文件（`Ctrl+H`）。
- **筛选**：按类型、日期和大小筛选，常用的条件可以保存。
- **在文件夹中搜索**：边输入边搜索，可包含或不包含子文件夹（`Ctrl+Shift+F`）。
- **预览面板**：所选文件的图片、文本和详细信息（`F11`）。
- **保存的布局**：需要时随时打开您那一组窗格和文件夹。
- **会话**：重新打开时保留原来的标签页和窗格。`Ctrl+Alt+W` 可恢复已关闭的标签页。
- **网页书签**：在文件夹旁以收藏集保存链接。

**处理文件**

- **撤销与重做**：`Ctrl+Z` 和 `Ctrl+Shift+Z`，并带历史记录（`Ctrl+Alt+Z`）。
- **复制尽在掌控**：显示进度、可以取消，每个冲突都由您选择：跳过、重命名、两者都保留、合并或替换。
- **粘贴图片**：按 `Ctrl+V` 将截图或复制的图片以 PNG 格式保存到当前文件夹。
- **压缩包**：将 `.zip`、`.tar`、`.tar.gz`、`.tar.xz`、`.tar.zst`、`.7z`、`.rar`（以及在 `bsdtar` 可用时的 `.iso`）作为只读文件夹浏览，直接打开其中的文件，通过应用内文件夹选择器安全解压，并可并行压缩为 ZIP、tar.gz、tar.xz、tar.zst、7z 和 RAR。
- **回收站**：查看里面的内容并还原。
- **属性**：占用空间、权限，照片、视频和 PDF 的详细信息，以及 SHA-256。

**您的电脑及其他**

- **驱动器**：可用空间一目了然。在 Linux 上可从侧边栏挂载和弹出。
- **网络**：打开系统中已挂载的网络文件夹（SMB、NFS、SSHFS、WebDAV）以及 Windows 记住的连接。在 Windows 和 Linux 上，还可以连接 SMB、WebDAV 和 SFTP 服务器，并在你要求时查找 SMB 服务器。
- **手机**：在 Linux 上通过 KDE Connect 发送文件，并浏览已配对的设备。
- **您的系统**：用任意应用打开、在当前文件夹打开终端（`F4`），还可按需将 Cajonera 设为默认文件管理器。
- **十种语言**：英语、西班牙语、法语、德语、意大利语、巴西葡萄牙语、简体中文、繁体中文、日语和韩语。

## 下载

**Cajonera 0.15.0**

Linux 需要 glibc 2.35 或更高版本（Ubuntu 22.04 或更新版本）。Windows 安装程序按用户安装且未签名，因此 SmartScreen 可能会发出警告。正在申请 SignPath Foundation 的免费签名：[Code signing policy](docs/code-signing-policy.md)（英文）。

| 平台 | 直接下载 |
| --- | --- |
| Windows x64 | [安装程序 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [软件包 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera_0.15.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [软件包 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera-0.15.0-1.x86_64.rpm) |
| Linux x86_64 | [按用户安装 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.AppImage) |
| macOS · Apple Silicon (实验性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-arm64.zip) |
| macOS · Intel (实验性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-x86_64.zip) |

Windows 便携版 ZIP 可解压到任意可写文件夹。在可执行文件旁保留 `portable.txt`，设置、状态和缓存就会存放在 `data/` 中；删除它则改回使用 `%APPDATA%` 和 `%LOCALAPPDATA%`，数据不会迁移。更新时下载新的 ZIP，并保留 `data/`。

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.0/SHA256SUMS) · [发行说明](docs/release-notes-0.15.0.md)

仍需在真实的 KDE Plasma 桌面和更多 Windows 电脑上测试：任何反馈都有帮助。

## 安装

在 Windows 上，打开安装程序即可。在 Linux 上，在下载的软件包所在目录运行适用于您发行版的命令（`.rpm` 未签名）：

```sh
sudo apt install ./cajonera_0.15.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.0-1.x86_64.rpm      # openSUSE
```

在 NixOS 上，或在已启用 Nix flakes 的其他 Linux 上：

```sh
nix run github:javicordero/cajonera
```

`nix build`、`nix develop` 和 NixOS 模块见 [安装 Cajonera](docs/install.md#nix-flake)。Cajonera 尚未收入 nixpkgs。

<details>
<summary><b>macOS（实验性）</b></summary>

macOS 支持仍属实验性，适用于 Apple Silicon (`aarch64`) 和 Intel (`x86_64`)。使用 Metal 渲染和原生 `⌘` 快捷键。内置的回收站视图读取 `~/.Trash`，还提供直达隐私设置中“完全磁盘访问权限”的入口，并可改用访达。Cajonera 可以在访达中显示项目、打开终端和浏览外置宗卷。

从[下载](#下载)部分获取适用于您 Mac 的 ZIP，打开后将 `Cajonera.app` 移到 `~/Applications`。Apple 未检查过此应用，因此 macOS 首次会阻止它：尝试打开后，前往**系统设置 → 隐私与安全性**，点击**仍要打开**。

您也可以从源代码构建应用并打包 ZIP：

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

为当前用户安装到 `~/Applications`。安装脚本在更改默认文件管理器前会询问，`[y/N]` 默认为“否”；它会自动备份，并可干净地恢复访达：

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

该应用包只有临时的 ad-hoc 签名：没有 Developer ID 签名，也未经公证。应用不会自动更新：每个版本请下载新的 ZIP。

</details>

<details>
<summary><b>从源代码构建</b></summary>

您需要 [rustup](https://rustup.rs/)（仓库固定使用 Rust **1.100.1**）、Git，在 Linux 上还需要 `libxkbcommon`、`wayland` 和可用的 Vulkan 驱动程序。如果 PATH 中有 `ffprobe` 和 `pdfinfo`，“属性”会显示更多媒体和 PDF 详细信息。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux，安装到 ~/.local
```

在 Windows x64 上，可执行文件为 `target\release\cajonera.exe`。要构建软件包，请参阅[打包](packaging/README.md)。

</details>

<details>
<summary><b>使用 AI 安装</b></summary>

要在 Linux 上从源代码安装，请将以下内容粘贴到可访问终端的智能体中。

```text
请从以下公共仓库为我的 Linux 用户安装 Cajonera：
https://github.com/javicordero/cajonera (v0.15.0).
检查 docs/install.md 中的要求：rustup 会根据 rust-toolchain.toml 选择
Rust 1.100.1，Linux 需要 libxkbcommon、wayland 和可用的 Vulkan 驱动程序。
请使用干净的副本，不要使用 sudo。
在仓库根目录中执行，任何步骤失败即停止：
cargo build --release --locked -p cajonera
./packaging/install.sh
检查可执行文件和桌面条目：
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
告诉我如何打开它，或者还缺少什么。
```

</details>

## 快捷键

| 操作 | 按键 |
| --- | --- |
| 新建标签页 / 关闭标签页 | `Ctrl+T` / `Ctrl+W` |
| 向左 / 向右移动标签页 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新建窗口 | `Ctrl+N` |
| 向右 / 向下拆分 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1 个、左右 2 个、上下 2 个、3 个或 4 个窗格 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 聚焦窗格 1–4 / 关闭窗格 | `Alt+1…4` / `Alt+Shift+W` |
| 搜索整台电脑 | `Ctrl+P` |
| 查找并执行任何操作 | `Ctrl+J` |
| 编辑位置 / 搜索 | `Ctrl+L` / `Ctrl+F` |
| 搜索子文件夹 | `Ctrl+Shift+F` |
| 隐藏文件 | `Ctrl+H` |
| 快速预览 | `空格` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Shift+Z` |
| 预览 / 属性 | `F11` / `Alt+Enter` |
| 在此处打开终端 / 设置 | `F4` / `Ctrl+,` |

[所有快捷键](docs/shortcuts.md)。

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software：一台老式计算机在屏幕上输入 4 8 15 16 23 42"></a></p>

Cajonera 是 **My PC, My Software** 的第 **004** 号项目。

其他项目：

- **#001** [Capturador](https://github.com/javicordero/capturador): 批量截图。
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): 在您输入时推荐命令的终端。
- **#003** [Marco](https://github.com/javicordero/marco): 可从照片中复制文字的图片查看器。

故事是这样的：

我一直想做点什么，却决定不了做什么。后来我想：为什么不全都做呢？

我从一个空白的 Arch Linux 系统开始，逐一开发自己需要的每个应用。

[探索 My PC, My Software →](https://mypcmysoftware.com/en/)

## 文档和隐私

Cajonera 没有帐户，也没有遥测。设置、会话和缩略图都保存在您的电脑上，删除的文件会进入系统回收站。`Ctrl+P` 在本地保存文件和文件夹名称的索引，绝不索引其内容。它还会在本地记住您最常打开的项目，以便优先显示；您可以在设置中关闭或清除。

[安装](docs/install.md) · [构建](docs/build.md) · [功能](docs/features.md) · [架构](docs/architecture.md) · [设计](docs/design.md) · [性能](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT 许可证](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
