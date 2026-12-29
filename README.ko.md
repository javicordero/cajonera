<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>모든 폴더를 제 서랍에.</strong></p>

<p align="center">Linux, Windows 및 macOS용 네이티브 파일 관리자 · 프리알파 · <em>My PC, My Software</em>의 프로젝트 #004</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="Linux · 0.7.3" src="https://img.shields.io/badge/Linux-0.7.3-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="Windows x64 · 0.7.3" src="https://img.shields.io/badge/Windows_x64-0.7.3-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.7.3.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera가 마음에 드시나요?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Ko-fi에서 개발 후원하기" src="https://img.shields.io/badge/Ko--fi%EC%97%90%EC%84%9C%20%EA%B0%9C%EB%B0%9C%20%ED%9B%84%EC%9B%90%ED%95%98%EA%B8%B0-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <b>한국어</b></p>

<p align="center">
  <a href="#주요-기능">주요 기능</a> ·
  <a href="#사용자-지정">사용자 지정</a> ·
  <a href="#my-pc-my-software">프로젝트 소개</a> ·
  <a href="#cajonera-073-다운로드">다운로드</a> ·
  <a href="#성능">성능</a> ·
  <a href="#ai로-설치">AI로 설치</a> ·
  <a href="#수동-설치">수동 설치</a> ·
  <a href="#단축키">단축키</a>
</p>

**상태:** v0.7.3에는 필터 메뉴, PC 전체 검색(`Ctrl+P`), 색상 태그, 홈 페이지, 사용자 지정할 수 있는 명령 모음이 추가되었습니다. [이슈를 등록](https://github.com/javicordero/cajonera/issues/new)하거나 [X](https://x.com/javicordero_dev)로 연락해 주세요.

[![Cajonera 시연: 내용이 살짝 보이는 폴더, 단계별로 펼쳐지는 드래그, 네 개의 창, 휴지통에 들어가는 종이 공](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[소리가 있는 동영상 다운로드](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## 주요 기능

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="사진을 네 단계의 폴더를 따라 드래그하여 마지막으로 열린 폴더에 한 번의 동작으로 놓는 모습"><br><b>폴더와 하위 폴더 사이에서 파일 이동</b><br>파일을 폴더 위에 올려두면 하위 폴더가 차례로 펼쳐집니다. 한 번의 동작으로 원하는 곳에 놓으세요.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="세 폴더의 포스터, 문서, 미디어를 서랍에 모은 뒤 하나를 꺼내고 나머지를 네 번째 폴더로 옮기는 모습"><br><b>서랍</b><br>여러 폴더에서 파일을 모아 한곳으로 모두 복사하거나 이동하세요.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="커서가 지나가면 사진이 살짝 보이는 폴더"><br><b>내용을 보여 주는 폴더</b><br>커서를 올리면 파일이 살짝 나옵니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="영역으로 선택한 사진 세 장을 한 묶음으로 폴더에 드래그하는 모습"><br><b>파일을 묶음으로 드래그</b><br>여러 개를 선택해 한꺼번에 옮기세요.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="창을 최대 네 개로 나누고 사진을 서로 드래그하는 모습"><br><b>여러 창</b><br>하나, 좌우 둘, 상하 둘, 셋 또는 넷. 창 사이에서 파일을 드래그하고 레이아웃을 저장하세요.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="폴더를 사진 보기로 바꾸고 3년 치를 스크롤한 뒤 특정 달로 돌아가는 모습"><br><b>사진 보기</b><br>이미지를 자르지 않고 보여 주며, 타임라인으로 원하는 월이나 연도로 이동할 수 있습니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="안전한 캐시를 정리한 다음 큰 항목에서 큰 다운로드를 선택하는 모습"><br><b>공간 확보</b><br>안전한 캐시를 지우고, 삭제하기 전에 가장 큰 항목을 검토하세요.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="문서를 종이 공으로 구겨 휴지통에 던지는 모습"><br><b>휴지통에 던지기</b><br>파일을 구겨서 골인시키세요. 쓸데없지만 멋진 기능입니다.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="아이콘이 커지면서 각 파일의 페이지, 표지 또는 프레임을 보여 주는 다운로드 폴더"><br><b>한눈에 알아보는 파일</b><br>파일에 담긴 페이지, 표지, 프레임 또는 유형 아이콘을 볼 수 있습니다.</td>
  </tr>
</table>

- **홈**: 새 탭에 고정한 파일과 폴더, 즐겨찾기, 레이아웃, 최근 항목, 디스크가 표시되며 입력란에서 원하는 폴더로 바로 이동할 수 있습니다.
- **범주별 검색**: 색인 없이 축소판과 키보드 탐색을 지원하며, 현재 폴더 또는 하위 폴더를 검색합니다.
- **검색할 수 있는 상황에 맞는 메뉴**: 마우스 오른쪽 버튼을 클릭하고 입력해 작업을 찾고, 자주 쓰는 작업은 맨 위에 고정하세요.
- **웹 북마크**: 폴더 옆에 링크를 컬렉션으로 보관하세요.
- **연결된 장치**: KDE Connect로 파일을 보내고, 가능한 경우 페어링된 SFTP 장치를 탐색하세요.
- **네트워크 위치**: 시스템의 기존 네트워크 마운트와 Windows에 저장된 연결을 사이드바에서 열 수 있습니다. Cajonera는 서버를 검색하거나 연결을 만들지 않습니다.
- **보기**: 자세히, 목록, 아이콘, 열, 종류별 그룹화, 폴더 크기, 탭, 미리 보기(`F11`). 폴더마다 보기와 정렬 순서를 기억하고 안쪽 폴더에도 적용할 수 있습니다(`Ctrl+Shift+S`).
- **더 유용한 세부 정보**: 속성에서 파일 형식을 확인하고, 경로 표시줄의 자동 완성을 사용하며, 폴더 아이콘과 색상을 바꾸세요.
- **나만의 도구 모음**: 마우스 오른쪽 버튼으로 클릭해 작업, 순서, 텍스트 표시 여부를 고르세요.
- **안전한 작업**: 충돌 처리, 진행률, 취소, 그리고 복원할 수 있는 휴지통.
- **내 데스크톱에 맞게**: 어둡게, 밝게 또는 시스템 테마. 영어, 스페인어, 프랑스어, 독일어, 이탈리아어, 브라질 포르투갈어, 중국어 간체, 중국어 번체, 일본어, 한국어를 지원합니다.

## 사용자 지정

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="설정에서 Cajonera를 어둡게, 밝게, 진한 회색으로 바꾸고 색상환에서 강조 색상과 배경 색조를 고른 뒤 배경 이미지를 추가하고 창 불투명도를 낮추는 모습"><br><b>나만의 스타일로</b><br>밝게, 어둡게 또는 진한 회색 테마와 강조 색상, 배경 색조를 고르고, 배경 이미지를 추가하고 창 불투명도를 조정하세요. 모두 실시간으로 미리 볼 수 있습니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="속성 창에서 사이드바를 사용자 지정하는 모습: 태그 표시, 장치를 아래쪽 패널로 드래그, 아이콘과 색상 선택, 섹션 구분선 켜기"><br><b>원하는 대로 꾸미는 사이드바</b><br>섹션을 위쪽과 아래쪽 패널에 배치하고, 아이콘과 색상을 고르고, 태그와 최근 항목을 표시하고, 밀도를 설정하세요.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: 화면에 4 8 15 16 23 42를 입력하는 오래된 컴퓨터"></a></p>

Cajonera는 **My PC, My Software**의 프로젝트 **#004**입니다.

다른 프로젝트:

- **#001** [Capturador](https://github.com/javicordero/capturador): 여러 스크린샷을 한 번에 캡처합니다.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): 입력하는 동안 명령을 제안하는 터미널입니다.
- **#003** [Marco](https://github.com/javicordero/marco): 사진 속 텍스트를 복사할 수 있는 이미지 뷰어입니다.

이야기는 이렇습니다.

무언가를 만들고 싶었지만 무엇을 만들지 정하지 못했습니다. 그러다 생각했습니다. 전부 만들면 어떨까?

아무것도 없는 Arch Linux 설치에서 시작해 필요한 앱을 하나씩 만들기 시작했습니다.

[My PC, My Software 둘러보기 →](https://mypcmysoftware.com/en/)

## Cajonera 0.7.3 다운로드

Linux에는 glibc 2.35 이상(Ubuntu 22.04 이상)이 필요합니다. Windows 설치 프로그램은 사용자별로 설치되며 서명되지 않아 SmartScreen 경고가 표시될 수 있습니다.

| 플랫폼 | 직접 다운로드 |
| --- | --- |
| Windows x64 | [설치 프로그램 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x64-portable.zip) |
| Debian / Ubuntu amd64 | [패키지 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/cajonera_0.7.3-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [패키지 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/cajonera-0.7.3-1.x86_64.rpm) |
| Linux x86_64 | [사용자별 설치 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x86_64.AppImage) |
| macOS · Apple Silicon (실험적) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-macos-arm64.zip) |
| macOS · Intel (실험적) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.7.3/SHA256SUMS) · [릴리스 노트](docs/release-notes-0.7.3.md)

실제 KDE Plasma 데스크톱과 더 많은 Windows 컴퓨터에서 테스트가 필요합니다. 어떤 의견이든 도움이 됩니다.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#cajonera-073-다운로드), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

You can also build the app from source and package the ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Install for the current user in `~/Applications`. The installer asks interactively, with `[y/N]` defaulting to No, before changing the default file manager; it creates an automatic backup and can cleanly restore Finder:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.7.3-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

The bundle has a provisional ad-hoc signature only: it has no Developer ID signature or notarization. The app does not update itself: download the new ZIP of each version.

## 성능

Cajonera는 [Rune](https://github.com/anomalyco/rune)을 기반으로 Rust로 작성되었으며 내장 브라우저가 없습니다. 큰 폴더는 순차적으로 불러오고 보이는 부분만 그립니다.

**Windows 11 · 데스크톱 · Ryzen 7 7800X3D · RTX 4080 SUPER**

| 측정 항목 | 결과 |
| :--- | ---: |
| 첫 프레임(중앙값, 6회 실행) | **0.23초** |
| 유휴 상태 메모리 | **115 MiB** |
| 항목 10,000개일 때 메모리 | **121 MiB** |
| 유휴 상태 CPU | 코어 하나의 **0.1%** |

빠른 컴퓨터에서 실제 폴더가 아닌 데모 장면으로 측정한 값입니다. 기준 노트북(HP Pavilion 15)에서는 아직 측정하지 않았습니다. [방법 및 세부 정보](docs/performance.md).

## AI로 설치

Linux에서 소스로 설치하려면 터미널을 사용할 수 있는 에이전트에 이 블록을 붙여넣으세요.

```text
다음 공개 저장소에서 내 Linux 사용자 계정에 Cajonera를 설치해 줘:
https://github.com/javicordero/cajonera (v0.7.3).
docs/install.md의 요구 사항을 확인해 줘. rustup은 rust-toolchain.toml에서
Rust 1.100.1을 선택하고, Linux에는 libxkbcommon, wayland, 작동하는
Vulkan 드라이버가 필요해. 깨끗한 사본을 사용하고 sudo는 쓰지 마.
저장소 루트에서 실행하고, 실패하는 단계가 있으면 멈춰:
cargo build --release --locked -p cajonera
./packaging/install.sh
실행 파일과 데스크톱 항목을 확인해 줘:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
여는 방법이나 빠진 것을 알려 줘.
```

## 수동 설치

[다운로드](#cajonera-073-다운로드)한 Linux 패키지로 배포판에 맞는 명령을 실행하세요. `.rpm`은 서명되지 않았습니다.

```sh
sudo apt install ./cajonera_0.7.3-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.7.3-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.7.3-1.x86_64.rpm      # openSUSE
```

직접 빌드하려면:

[rustup](https://rustup.rs/)(저장소는 Rust **1.100.1**로 고정)과 Git이 필요하며, Linux에서는 `libxkbcommon`, `wayland`, 작동하는 Vulkan 드라이버도 필요합니다. PATH에 `ffprobe`와 `pdfinfo`가 있으면 속성에 미디어와 PDF 세부 정보가 더 표시됩니다.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, ~/.local에 설치
```

Windows x64에서 실행 파일은 `target\release\cajonera.exe`입니다. 패키지를 만들려면 [패키징](packaging/README.md)을 참조하세요.

## 단축키

| 동작 | 키 |
| --- | --- |
| 새 탭 / 탭 닫기 | `Ctrl+T` / `Ctrl+W` |
| 탭을 왼쪽 / 오른쪽으로 이동 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 새 창 | `Ctrl+N` |
| 오른쪽 / 아래로 분할 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 창 1개, 좌우 2개, 상하 2개, 3개 또는 4개 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 창 1–4로 이동 / 창 닫기 | `Alt+1…4` / `Alt+Shift+W` |
| 위치 편집 / 검색 | `Ctrl+L` / `Ctrl+F` |
| 하위 폴더 검색 | `Ctrl+Shift+F` |
| 숨김 파일 | `Ctrl+H` |
| 미리 보기 / 속성 | `F11` / `Alt+Enter` |
| 여기에서 터미널 열기 / 설정 | `F4` / `Ctrl+,` |

[모든 단축키](docs/shortcuts.md).

## 문서 및 개인정보

Cajonera에는 계정도 원격 분석도 없습니다. 설정, 세션, 축소판은 사용자의 컴퓨터에 남고, 삭제한 파일은 시스템 휴지통으로 이동하며, 검색은 색인을 보관하지 않습니다.

[설치](docs/install.md) · [빌드](docs/build.md) · [기능](docs/features.md) · [아키텍처](docs/architecture.md) · [디자인](docs/design.md) · [성능](docs/performance.md) · [MIT 라이선스](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
