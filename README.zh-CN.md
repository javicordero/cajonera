<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>每个文件夹，各归其屉。</strong></p>

<p align="center">适用于 Linux、Windows 和 macOS 的原生文件管理器 · 预览阶段 (Pre-alpha) · <em>My PC, My Software</em> 的第 004 号项目</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>喜欢 Cajonera 吗？</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="在 Ko-fi 上支持开发" src="https://img.shields.io/badge/%E5%9C%A8%20Ko--fi%20%E4%B8%8A%E6%94%AF%E6%8C%81%E5%BC%80%E5%8F%91-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <b>简体中文</b> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#亮点">亮点</a> ·
  <a href="#个性化">个性化</a> ·
  <a href="#my-pc-my-software">项目介绍</a> ·
  <a href="#下载-cajonera-073">下载</a> ·
  <a href="#性能">性能</a> ·
  <a href="#使用-ai-安装">使用 AI 安装</a> ·
  <a href="#手动安装">手动安装</a> ·
  <a href="#快捷键">快捷键</a>
</p>

**状态：** v0.8.0 新增了按面板显示的标签栏、带引导线的分屏停靠、跨窗口拖拽标签（`Ctrl+N`）以及网络目录列表修复。欢迎[提交 issue](https://github.com/javicordero/cajonera/issues/new)，或在 [X](https://x.com/javicordero_dev) 上联系我。

[![Cajonera 演示：露出内容的文件夹、级联拖动、四个窗格，以及投进回收站的纸团](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[下载有声视频](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## 亮点

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="将一张照片拖过四层级联展开的文件夹，一气呵成地放进最后打开的那个"><br><b>在文件夹及其子文件夹之间移动文件</b><br>将文件悬停在文件夹上，其子文件夹便会级联展开。一个动作即可放到任意位置。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="将三个文件夹中的海报、文档和媒体收集到抽屉，取出一个，再把其余的移动到第四个文件夹"><br><b>抽屉</b><br>从多个文件夹收集文件，再一起复制或移动到同一处。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="光标经过时，文件夹露出其中的照片"><br><b>看得见内容的文件夹</b><br>悬停即可让其中的文件探出头来。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="框选三张照片，并叠成一摞拖入文件夹"><br><b>成摞拖动文件</b><br>选择多个文件，一次全部移动。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="将窗口拆分为最多四个窗格，并在它们之间拖动照片"><br><b>多窗格</b><br>单个、左右两个、上下两个、三个或四个。在窗格之间拖动文件，并保存您的布局。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="文件夹切换到照片视图，滚动浏览三年的照片，再跳回某个月份"><br><b>照片视图</b><br>图片不裁剪，并可通过时间线跳转到任意月份或年份。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="清理安全缓存，然后在“大型项目”中选择一个大型下载"><br><b>释放空间</b><br>清除安全缓存，并在删除前检查占用最多的项目。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="一份文档被揉成纸团并投进垃圾桶"><br><b>投进回收站</b><br>把文件揉成一团，投篮命中：荒唐又痛快。</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="“下载”文件夹中的图标放大，显示每个文件的页面、封面或画面"><br><b>一眼认出每个文件</b><br>直接看到其中的页面、封面或画面，或显示其类型图标。</td>
  </tr>
</table>

- **主页**：新标签页显示已固定的文件和文件夹、收藏夹、布局、最近使用的项目和磁盘，并可通过输入框前往任意文件夹。
- **按类别搜索**：无需索引，支持缩略图和键盘导航；可搜索当前文件夹或子文件夹。
- **可搜索的右键菜单**：点击右键后直接输入即可查找操作，并可将最常用的操作固定到顶部。
- **网页书签**：在文件夹旁以收藏集保存链接。
- **已连接的设备**：通过 KDE Connect 发送文件，并在可用时浏览已配对的 SFTP 设备。
- **网络位置**：从侧边栏打开系统中已有的网络挂载和 Windows 记住的连接；Cajonera 不会发现服务器或创建连接。
- **视图**：详细信息、列表、图标和分栏，按种类分组、文件夹大小、标签页和预览（`F11`）。每个文件夹都可以记住自己的视图和排序，并应用到其中的文件夹（`Ctrl+Shift+S`）。
- **更多实用细节**：在“属性”中查看文件格式，使用路径栏补全，并自定义文件夹图标和颜色。
- **自定义工具栏**：右键点击即可选择操作、顺序以及哪些显示文字。
- **安全的操作**：冲突处理、进度、取消，以及可还原的回收站。
- **融入您的桌面**：深色、浅色或跟随系统的主题，支持英语、西班牙语、法语、德语、意大利语、巴西葡萄牙语、简体中文、繁体中文、日语和韩语。

## 个性化

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="在“设置”中将 Cajonera 从深色切换到浅色再到深灰色，然后在色轮上选择强调色和背景色调，添加背景图片并降低窗口不透明度"><br><b>打造您的风格</b><br>选择浅色、深色或深灰色主题，挑选强调色和背景色调，添加背景图片并调整窗口不透明度，全程实时预览。</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="在属性窗口中自定义侧边栏：显示标签，将设备拖到底部面板，在色轮上选择图标和颜色，并开启分区分隔线"><br><b>随心定制的侧边栏</b><br>在顶部和底部面板中排列分区，选择图标和颜色，显示标签和最近使用的项目，并设置密度。</td>
  </tr>
</table>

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

## 下载 Cajonera 0.8.0

Linux 需要 glibc 2.35 或更高版本（Ubuntu 22.04 或更新版本）。Windows 安装程序按用户安装且未签名，因此 SmartScreen 可能会发出警告。

| 平台 | 直接下载 |
| --- | --- |
| Windows x64 | [安装程序 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [软件包 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [软件包 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [按用户安装 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (实验性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (实验性) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [发行说明](docs/release-notes-0.8.0.md)

仍需在真实的 KDE Plasma 桌面和更多 Windows 电脑上测试：任何反馈都有帮助。

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#下载-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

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

## 性能

Cajonera 使用 Rust 编写，基于 [Rune](https://github.com/anomalyco/rune)，没有内嵌浏览器。大型文件夹以流式方式加载，视图只绘制可见内容。

**Windows 11 · 台式机 · Ryzen 7 7800X3D · RTX 4080 SUPER**

| 指标 | 结果 |
| :--- | ---: |
| 首帧（中位数，6 次启动） | **0.23 秒** |
| 空闲时内存 | **115 MiB** |
| 包含 10,000 个项目时的内存 | **121 MiB** |
| 空闲时 CPU | 单个核心的 **0.1%** |

以上为高性能电脑上的演示场景，并非真实文件夹；参考笔记本电脑（HP Pavilion 15）尚未测量。[方法和详情](docs/performance.md)。

## 使用 AI 安装

要在 Linux 上从源代码安装，请将以下内容粘贴到可访问终端的智能体中。

```text
请从以下公共仓库为我的 Linux 用户安装 Cajonera：
https://github.com/javicordero/cajonera (v0.8.0).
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

## 手动安装

[下载](#下载-cajonera-073) Linux 软件包后，运行适用于您的发行版的命令。`.rpm` 未签名：

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

自行构建：

您需要 [rustup](https://rustup.rs/)（仓库固定使用 Rust **1.100.1**）、Git，在 Linux 上还需要 `libxkbcommon`、`wayland` 和可用的 Vulkan 驱动程序。如果 PATH 中有 `ffprobe` 和 `pdfinfo`，“属性”会显示更多媒体和 PDF 详细信息。

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux，安装到 ~/.local
```

在 Windows x64 上，可执行文件为 `target\release\cajonera.exe`。要构建软件包，请参阅[打包](packaging/README.md)。

## 快捷键

| 操作 | 按键 |
| --- | --- |
| 新建标签页 / 关闭标签页 | `Ctrl+T` / `Ctrl+W` |
| 向左 / 向右移动标签页 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 新建窗口 | `Ctrl+N` |
| 向右 / 向下拆分 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1 个、左右 2 个、上下 2 个、3 个或 4 个窗格 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 聚焦窗格 1–4 / 关闭窗格 | `Alt+1…4` / `Alt+Shift+W` |
| 编辑位置 / 搜索 | `Ctrl+L` / `Ctrl+F` |
| 搜索子文件夹 | `Ctrl+Shift+F` |
| 隐藏文件 | `Ctrl+H` |
| 预览 / 属性 | `F11` / `Alt+Enter` |
| 在此处打开终端 / 设置 | `F4` / `Ctrl+,` |

[所有快捷键](docs/shortcuts.md).

## 文档和隐私

Cajonera 没有帐户，也没有遥测。设置、会话和缩略图都保存在您的电脑上，删除的文件会进入系统回收站，搜索不保留索引。

[安装](docs/install.md) · [构建](docs/build.md) · [功能](docs/features.md) · [架构](docs/architecture.md) · [设计](docs/design.md) · [性能](docs/performance.md) · [MIT 许可证](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
