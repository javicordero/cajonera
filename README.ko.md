<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Linux, Windows 및 macOS용 네이티브 파일 관리자 · 프리알파 · <em>My PC, My Software</em>의 프로젝트 #004</p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Linux · 0.15.1" src="https://img.shields.io/badge/Linux-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Windows x64 · 0.15.1" src="https://img.shields.io/badge/Windows_x64-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.1.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera가 마음에 드시나요?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Ko-fi에서 개발 후원하기" src="https://img.shields.io/badge/Ko--fi%EC%97%90%EC%84%9C%20%EA%B0%9C%EB%B0%9C%20%ED%9B%84%EC%9B%90%ED%95%98%EA%B8%B0-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <b>한국어</b></p>

<p align="center">
  <a href="#기능">기능</a> ·
  <a href="#성능">성능</a> ·
  <a href="#사용자-지정">사용자 지정</a> ·
  <a href="#다운로드">다운로드</a> ·
  <a href="#설치">설치</a> ·
  <a href="#단축키">단축키</a> ·
  <a href="#my-pc-my-software">프로젝트 소개</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera 시연: 서랍에 모은 파일, 분할 창으로 끌어다 놓은 탭, 내용이 살짝 보이는 폴더, 여섯 가지 테마, 휴지통에 들어가는 종이 공"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ 소리가 있는 동영상 보기</b></a> · 2:06 · 1080p60 · 30 MB</p>

**상태:** v0.15.1은 프리알파입니다. 새 사이드바 클라우드 섹션에서 rclone 원격을 마운트하고, CipherNest 비밀 폴더로 파일을 보호하며, Linux에서 KDE/KIO 서비스 메뉴를 사용하고, 더 다양한 방식으로 폴더를 정렬하고 사용자 지정할 수 있습니다. [이슈를 등록](https://github.com/javicordero/cajonera/issues/new)하거나 [X](https://x.com/javicordero_dev)로 연락해 주세요.

## 기능

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="1월, 인물, 디자인 폴더의 파일을 서랍에 넣은 뒤 셀렉션 폴더로 한꺼번에 복사하는 모습"><br><b>서랍</b><br>여러 폴더에서 파일을 담고, 서랍을 연 채 계속 둘러본 다음, 한곳으로 모두 복사하거나 이동하세요.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="탭을 옆, 아래, 위로 끌어 분할 창 네 개를 만들고 Ctrl을 누른 채 하나를 복사하는 모습"><br><b>분할 창이 되는 탭</b><br>탭을 원하는 가장자리로 끌면 그 자리에 붙습니다. 각자 탭을 가진 창을 네 개까지 만들 수 있고, <code>Ctrl</code>을 누르면 복사됩니다.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="사진을 폴더 위에 올려두면 하위 폴더가 차례로 열리고 세 단계 아래에 놓는 모습"><br><b>단계별로 펼쳐지는 폴더</b><br>파일을 폴더 위에 올려두면 하위 폴더가 이어서 열립니다. 한 번의 드래그로 원하는 깊이에 놓으세요.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="디자인 폴더에서 Ctrl+P를 누르고 Luna를 입력해 보관, 8월에 있는 사진을 찾아 이동하는 모습"><br><b><code>Ctrl+P</code>로 PC 전체 검색</b><br>어디에 있든 컴퓨터 어느 곳의 파일과 폴더든 찾아 바로 데려다 줍니다.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J로 팔레트를 열고 split r을 입력해 창을 나누고 photos를 입력해 보기를 바꾸는 모습"><br><b><code>Ctrl+J</code>로 모든 작업 실행</b><br>창 나누기, 크기순 정렬, 폴더 만들기처럼 하고 싶은 일을 입력하고 <code>Enter</code>를 누르세요. 단축키도 옆에 표시됩니다.</td>
  </tr>
</table>

## 성능

Cajonera는 [Rune](https://github.com/anomalyco/rune)을 기반으로 Rust로 작성되었으며 내장 브라우저가 없습니다. 큰 폴더는 순차적으로 불러오고 보이는 부분만 그리며, 캐시와 보조 프로세스는 유휴 상태가 되면 즉시 메모리를 해제합니다.

**창이 나타날 때까지의 시간.** 빈 폴더든 파일이 100만 개인 폴더든 50 ms 미만입니다.

<p align="center"><img src="docs/assets/performance/window-ko.webp" width="100%" alt="창이 나타날 때까지의 시간. 빈 폴더: Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, 파일 탐색기 357 ms. 파일 1,000개: Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, 파일 탐색기 375 ms. 파일 10,000개: Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, 파일 탐색기 398 ms. 파일 100,000개: Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, 파일 탐색기 615 ms. 파일 1,000,000개: Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, 파일 탐색기 2,692 ms. 사진 2,000장: Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, 파일 탐색기 428 ms"></p>

**이동, 삭제, 복사 시간.** 파일 20,000개 이동에 4.02 s, 파일 탐색기는 70.06 s가 걸립니다. 삭제와 휴지통으로 이동에서도 Cajonera가 가장 빨랐습니다. 아직 출시되지 않은 개발 중인 엔진에서는 작은 파일 10,001개와 20,011개 복사에서도 가장 빨랐습니다(예비 결과).

<p align="center"><img src="docs/assets/performance/file-operations-ko.webp" width="100%" alt="이동, 삭제, 복사 시간. 빈 파일 20,000개 이동: Cajonera 4.02 s, RustyFiles 8.95 s, Arke 14.63 s, 파일 탐색기 70.06 s. 파일 20,011개 영구 삭제: Cajonera 0.66 s, Arke 0.77 s, RustyFiles 0.88 s, 파일 탐색기 7.46 s. 파일 20,011개를 휴지통으로 이동: Cajonera 0.24 s, RustyFiles 0.25 s, Arke 0.35 s, 파일 탐색기 3.02 s. 2 GB 파일 1개 복사*: RustyFiles 0.43 s, Cajonera 0.45 s, 파일 탐색기 0.48 s, Arke 비교 불가. 작은 파일 10,001개 복사*: Cajonera 1.29 s, RustyFiles 1.43 s, 파일 탐색기 18.98 s, Arke 비교 불가. 작은 파일 20,011개 복사*: Cajonera 2.72 s, RustyFiles 3.10 s, Arke 3.57 s, 파일 탐색기 43.69 s"></p>

**압축 해제와 목록 표시 시간.** 파일 10,019개가 든 ZIP을 푸는 데 1.28 s, 파일 탐색기는 28.62 s가 걸립니다. 7z에서도 Cajonera가 가장 빨랐고, 파일 100만 개의 목록을 약 0.5초에 표시합니다. 개발 중인 엔진은 파일 100,000개를 29.1 ms에 표시하고 정렬하며, 역시 가장 빠릅니다(예비 결과).

<p align="center"><img src="docs/assets/performance/archives-ko.webp" width="100%" alt="압축 해제와 목록 표시 시간. 파일 10,019개 ZIP 압축 해제: Cajonera 1.28 s, RustyFiles 1.62 s, Arke 7.11 s, 파일 탐색기 28.62 s. 파일 10,000개 7z 압축 해제: Cajonera 2.03 s, RustyFiles 2.24 s. 파일 100,000개 목록 표시와 정렬*: Cajonera 29.1 ms, RustyFiles 34.1 ms, Arke 51.7 ms. 파일 1,000,000개 목록 표시와 정렬: Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe SSD · Microsoft Defender 활성

그래프는 일부 테스트입니다. [방법 및 세부 정보](docs/performance.md). \* [엔진의 변경 사항과 한계](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### 더 많은 기능

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z를 폴더처럼 열고, Cajonera 창에서 Picks에 압축을 푼 뒤 Portraits 폴더를 RAR로 압축"><br><b>파일 관리자에 내장된 압축 프로그램</b><br>ZIP, 7z, RAR, TAR를 일반 폴더처럼 열고, 원하는 곳에 풀고, 여섯 가지 형식으로 압축하세요. 다른 프로그램을 설치할 필요가 없습니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Cats.7z 안에서 사진 두 장을 골라 그것만 압축 해제"><br><b>필요한 것만 꺼내기</b><br>압축 파일에 들어가 파일 몇 개를 고르고 그것만 풀 수 있습니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="Portraits 폴더를 다른 이름, 7z 형식, 최대 수준으로 압축"><br><b>원하는 방식으로 압축</b><br>이름, 형식, 수준(빠름, 보통, 최대)을 선택하세요. 프로세서 코어를 하나만 남기고 모두 사용합니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="탭을 윈도우 밖으로 끌면 새 윈도우가 되고 다시 돌아오는 모습"><br><b>윈도우를 오가는 탭</b><br>밖으로 끌면 별도의 윈도우에서 열립니다. 언제든 다시 가져올 수 있습니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="사진 세 장을 한 묶음으로 끌고, 놓기 전에 탭을 바꾸는 모습"><br><b>파일을 묶음으로 드래그</b><br>여러 개를 한 번에 옮기고, 손을 떼지 않은 채 탭을 바꾸세요.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="커서가 지나가면 사진이 살짝 보이는 폴더"><br><b>내용을 보여 주는 폴더</b><br>폴더에 커서를 올리면 열지 않아도 파일이 살짝 나옵니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="스페이스 바로 사진과 텍스트 파일을 차례로 빠르게 미리 보는 모습"><br><b>빠른 미리 보기</b><br><code>스페이스</code> 키로 사진을 보거나 텍스트 파일을 읽고, 다시 눌러 닫으세요.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="미리 보기에서 메모의 한 구절을 선택해 복사한 다음, 사진을 확대하고 끌어서 둘러보는 모습"><br><b>파일을 열지 않고 텍스트 복사, 사진 확대와 이동까지</b><br><code>스페이스</code> 키를 누르고 필요한 부분을 선택해 복사하세요. 사진은 <code>Ctrl</code> + 휠로 확대하고 끌어서 이동합니다.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="구문 강조와 줄 번호가 있는 Rust 코드, 고정 헤더와 일반 텍스트 전환이 있는 CSV 표, 접고 펼칠 수 있는 JSON 트리, 잘못된 JSON 오류 배너를 빠른 미리 보기로 보여 주는 모습"><br><b>코드, CSV 표, JSON 트리와 오디오·비디오까지 미리 보기에서 바로</b><br>구문 강조와 줄 번호로 코드를 읽고, CSV·TSV를 표로 탐색하며, JSON을 오류 위치와 함께 트리로 보고 빠른 미리 보기에서 오디오와 비디오를 재생할 수 있습니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="파노라마, 세로, 정사각형 이미지가 있는 사진 보기를 월별로 스크롤하는 모습"><br><b>사진 보기</b><br>모든 이미지를 자르지 않고 보여 주며, 타임라인으로 원하는 달로 이동합니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="아이콘이 커지며 PDF 표지, 스프레드시트, 사진, 동영상 프레임, 책 표지를 보여 주는 모습"><br><b>한눈에 알아보는 파일</b><br>파일에 담긴 페이지, 표지, 프레임 또는 유형 아이콘을 보여 줍니다. <code>Ctrl</code> + 휠로 크기를 바꿉니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="공간 확보가 같은 사진의 사본 두 개를 찾아 하나를 선택하는 모습"><br><b>공간 확보</b><br>안전한 캐시를 지우고, 가장 큰 파일을 검토하고, 중복 파일을 찾으세요. 사본 하나는 항상 남습니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="구겨서 종이 공이 된 스케치가 링을 맞고 휴지통에 들어가는 모습"><br><b>휴지통에 던지기</b><br>파일을 구겨서 골인시키세요. 쓸데없지만 멋집니다.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="USB Drive 연결이 끊기면 복사가 일시 중지되고 작업 센터와 상태 표시줄에서 대기하다가 다시 연결되면 자동으로 재개되어 완료되는 모습"><br><b>기다려 주는 복사</b><br>복사 중 드라이브나 네트워크 공유가 끊어져도 파일마다 실패하지 않고 멈추었다가 같은 드라이브가 돌아오면 자동으로 이어서 진행합니다.</td>
  </tr>
</table>

## 사용자 지정

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="같은 윈도우를 보라, 연분홍, 초록, 하늘색, 연한 복숭아색, 미드나잇으로 보여 주는 모습"><br><b>나만의 색상</b><br>어둡게, 밝게 또는 회색에 강조 색상, 배경 색조, 배경 이미지, 불투명도를 더하세요.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="여기서 기억으로 한 폴더는 사진 보기, 다른 폴더는 목록으로 유지하는 모습"><br><b>폴더마다 다른 보기</b><br>여기는 사진, 저기는 목록. 보기와 정렬 순서를 기억하고 안쪽 폴더에도 적용할 수 있습니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="폴더를 홈에 고정하고 숨긴 블록을 다시 표시하는 모습"><br><b>나만의 홈</b><br>새 탭마다 고정 항목, 즐겨찾기, 레이아웃, 최근 항목, 디스크, 태그가 나옵니다. 블록마다 옮기거나 숨길 수 있습니다.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="상황에 맞는 메뉴에 입력해 서랍에 넣기를 찾고 맨 위에 고정하는 모습"><br><b>검색되는 메뉴</b><br>마우스 오른쪽 버튼을 클릭하고 입력해 작업을 찾고, 자주 쓰는 작업은 고정하세요.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="공유 버튼을 도구 모음으로 끌어다 놓는 모습"><br><b>나만의 도구 모음</b><br>버튼과 순서, 텍스트를 표시할 버튼을 고르세요.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="PC 전체 검색 단축키를 Ctrl+P에서 Ctrl+K로 바꾸는 모습"><br><b>나만의 단축키</b><br>설정에서 작업마다 키를 바꾸세요.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="분홍색으로 칠한 폴더, 고양이 아이콘을 쓴 폴더, 태그가 붙은 파일"><br><b>색상, 아이콘, 태그</b><br>폴더에 색을 입히고, 이미지를 아이콘으로 쓰고, 파일에 태그를 붙이세요.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="사이드바 섹션 아이콘이 색상환에서 보라색에서 주황색으로 바뀌는 모습"><br><b>원하는 대로 꾸미는 사이드바</b><br>섹션을 두 패널에 배치하고 아이콘, 색상, 밀도를 고르세요.</td>
  </tr>
</table>

## 이 밖에도

**둘러보고 찾기**

- **네 가지 보기:** 자세히, 목록, 아이콘, 열. 폴더 크기와 숨김 파일(`Ctrl+H`)도 표시합니다.
- **필터:** 유형, 날짜, 크기로 거르고, 자주 쓰는 필터는 저장할 수 있습니다.
- **폴더에서 검색:** 입력하는 대로 찾으며, 하위 폴더를 포함할 수도 있습니다(`Ctrl+Shift+F`).
- **미리 보기 패널:** 선택한 파일의 이미지, 텍스트, 세부 정보를 보여 줍니다(`F11`).
- **저장한 레이아웃:** 분할 창과 폴더 구성을 필요할 때 다시 여세요.
- **세션:** 같은 탭과 분할 창으로 다시 열립니다. `Ctrl+Alt+W`로 닫은 탭을 되살립니다.
- **웹 북마크:** 폴더 옆에 링크를 컬렉션으로 보관하세요.

**파일 작업**

- **실행 취소와 다시 실행:** `Ctrl+Z`와 `Ctrl+Shift+Z`, 그리고 작업 기록(`Ctrl+Alt+Z`).
- **마음대로 다루는 복사:** 진행률을 보고 취소할 수 있으며, 충돌마다 건너뛰기, 이름 바꾸기, 둘 다 유지, 병합, 바꾸기 중에서 고릅니다.
- **이미지 붙여넣기:** `Ctrl+V`로 스크린샷이나 복사한 이미지를 현재 폴더에 PNG로 저장합니다.
- **압축 파일:** `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar`(`bsdtar`가 있는 경우 `.iso` 포함)을 읽기 전용 폴더로 탐색하고, 안의 파일을 열고, 앱 내 폴더 선택기로 안전하게 압축을 해제하며, ZIP, tar.gz, tar.xz, tar.zst, 7z, RAR로 병렬 압축할 수 있습니다.
- **휴지통:** 안에 무엇이 있는지 보고 복원하세요.
- **속성:** 디스크 할당 크기, 권한, 사진·동영상·PDF 세부 정보, SHA-256.

**내 컴퓨터와 그 너머**

- **드라이브:** 남은 공간이 한눈에 보입니다. Linux에서는 사이드바에서 마운트하고 꺼낼 수 있습니다.
- **네트워크:** 시스템에 이미 마운트된 네트워크 폴더(SMB, NFS, SSHFS, WebDAV)와 Windows가 기억하는 연결을 엽니다. Windows와 Linux에서는 SMB, WebDAV 및 SFTP 서버에 연결하고, 요청 시 SMB 서버를 검색할 수도 있습니다.
- **휴대전화:** Linux에서 KDE Connect로 파일을 보내고 페어링된 장치를 탐색합니다.
- **내 시스템:** 원하는 앱으로 열기, 폴더에서 터미널 열기(`F4`), 원한다면 Cajonera를 기본 파일 관리자로 지정할 수 있습니다.
- **10개 언어:** 영어, 스페인어, 프랑스어, 독일어, 이탈리아어, 브라질 포르투갈어, 중국어 간체, 중국어 번체, 일본어, 한국어.

## 다운로드

**Cajonera 0.15.1**

Linux에는 glibc 2.35 이상(Ubuntu 22.04 이상)이 필요합니다. Windows 설치 프로그램은 사용자별로 설치되며 서명되지 않아 SmartScreen 경고가 표시될 수 있습니다. SignPath Foundation의 무료 서명을 신청하고 있습니다: [Code signing policy](docs/code-signing-policy.md)(영어).

| 플랫폼 | 직접 다운로드 |
| --- | --- |
| Windows x64 | [설치 프로그램 (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-portable.zip) |
| Debian / Ubuntu amd64 | [패키지 (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera_0.15.1-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [패키지 (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera-0.15.1-1.x86_64.rpm) |
| Linux x86_64 | [사용자별 설치 (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.AppImage) |
| macOS · Apple Silicon (실험적) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-arm64.zip) |
| macOS · Intel (실험적) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-x86_64.zip) |

Windows 포터블 ZIP은 쓰기 가능한 폴더에 압축을 풀어 사용합니다. 실행 파일 옆에 `portable.txt`를 두면 설정, 상태, 캐시가 `data/`에 저장됩니다. 이 파일을 삭제하면 데이터를 옮기지 않고 `%APPDATA%`와 `%LOCALAPPDATA%`로 돌아갑니다. 업데이트하려면 새 ZIP을 내려받고 `data/`를 보존하세요.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.1/SHA256SUMS) · [릴리스 노트](docs/release-notes-0.15.1.md)

실제 KDE Plasma 데스크톱과 더 많은 Windows 컴퓨터에서 테스트가 필요합니다. 어떤 의견이든 도움이 됩니다.

## 설치

Windows에서는 설치 프로그램을 실행하세요. Linux에서는 내려받은 패키지가 있는 곳에서 배포판에 맞는 명령을 실행하세요(`.rpm`은 서명되지 않았습니다).

```sh
sudo apt install ./cajonera_0.15.1-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.1-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.1-1.x86_64.rpm      # openSUSE
```

NixOS이거나 Nix flakes를 켠 다른 Linux에서는:

```sh
nix run github:javicordero/cajonera
```

`nix build`, `nix develop`, NixOS 모듈은 [Cajonera 설치](docs/install.md#nix-flake)를 보세요. Cajonera는 nixpkgs에 없습니다.

<details>
<summary><b>macOS(실험적)</b></summary>

macOS 지원은 Apple Silicon(`aarch64`)과 Intel(`x86_64`)에서 실험적입니다. Metal 렌더링과 기본 `⌘` 단축키를 사용합니다. 내장 휴지통 보기는 `~/.Trash`를 읽으며, 전체 디스크 접근 권한을 위한 개인정보 보호 설정 바로 가기와 Finder를 대신 쓰는 방법도 제공합니다. Cajonera는 Finder에서 항목 보기, 터미널 열기, 외장 볼륨 탐색을 지원합니다.

[다운로드](#다운로드)에서 Mac에 맞는 ZIP을 받아 열고 `Cajonera.app`을 `~/Applications`로 옮기세요. Apple이 확인하지 않은 앱이라 처음에는 macOS가 차단합니다. 한 번 열어 본 뒤 **시스템 설정 → 개인정보 보호 및 보안**에서 **그래도 열기**를 누르세요.

소스에서 앱을 빌드하고 ZIP으로 패키징할 수도 있습니다.

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

현재 사용자용으로 `~/Applications`에 설치합니다. 설치 프로그램은 기본 파일 관리자를 바꾸기 전에 물어보며 `[y/N]`의 기본값은 아니요입니다. 자동으로 백업을 만들고 Finder를 깔끔하게 복원할 수 있습니다.

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.1-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

번들에는 임시 ad-hoc 서명만 있고 Developer ID 서명이나 공증은 없습니다. 앱은 스스로 업데이트하지 않으므로 버전마다 새 ZIP을 내려받으세요.

</details>

<details>
<summary><b>소스에서 빌드</b></summary>

[rustup](https://rustup.rs/)(저장소는 Rust **1.100.1**로 고정)과 Git이 필요하며, Linux에서는 `libxkbcommon`, `wayland`, 작동하는 Vulkan 드라이버도 필요합니다. PATH에 `ffprobe`와 `pdfinfo`가 있으면 속성에 미디어와 PDF 세부 정보가 더 표시됩니다.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, ~/.local에 설치
```

Windows x64에서 실행 파일은 `target\release\cajonera.exe`입니다. 패키지를 만들려면 [패키징](packaging/README.md)을 참조하세요.

</details>

<details>
<summary><b>AI로 설치</b></summary>

Linux에서 소스로 설치하려면 터미널을 사용할 수 있는 에이전트에 이 블록을 붙여넣으세요.

```text
다음 공개 저장소에서 내 Linux 사용자 계정에 Cajonera를 설치해 줘:
https://github.com/javicordero/cajonera (v0.15.1).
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

</details>

## 단축키

| 동작 | 키 |
| --- | --- |
| 새 탭 / 탭 닫기 | `Ctrl+T` / `Ctrl+W` |
| 탭을 왼쪽 / 오른쪽으로 이동 | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| 새 창 | `Ctrl+N` |
| 오른쪽 / 아래로 분할 | `Alt+Shift+→` / `Alt+Shift+↓` |
| 창 1개, 좌우 2개, 상하 2개, 3개 또는 4개 | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| 창 1–4로 이동 / 창 닫기 | `Alt+1…4` / `Alt+Shift+W` |
| PC 전체 검색 | `Ctrl+P` |
| 작업을 찾아 실행 | `Ctrl+J` |
| 위치 편집 / 검색 | `Ctrl+L` / `Ctrl+F` |
| 하위 폴더 검색 | `Ctrl+Shift+F` |
| 숨김 파일 | `Ctrl+H` |
| 빠른 미리 보기 | `스페이스` |
| 실행 취소 / 다시 실행 | `Ctrl+Z` / `Ctrl+Shift+Z` |
| 미리 보기 / 속성 | `F11` / `Alt+Enter` |
| 여기에서 터미널 열기 / 설정 | `F4` / `Ctrl+,` |

[모든 단축키](docs/shortcuts.md).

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

## 문서 및 개인정보

Cajonera에는 계정도 원격 분석도 없습니다. 설정, 세션, 축소판은 사용자의 컴퓨터에 남고, 삭제한 파일은 시스템 휴지통으로 이동합니다. `Ctrl+P`는 파일과 폴더 이름의 색인을 컴퓨터에 보관하며, 내용은 절대 담지 않습니다. 자주 여는 항목도 컴퓨터에 기억해 먼저 보여 주며, 설정에서 끄거나 지울 수 있습니다.

[설치](docs/install.md) · [빌드](docs/build.md) · [기능](docs/features.md) · [아키텍처](docs/architecture.md) · [디자인](docs/design.md) · [성능](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT 라이선스](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
