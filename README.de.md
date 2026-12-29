<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Jeder Ordner in seiner Schublade.</strong></p>

<p align="center">Nativer Dateimanager für Linux, Windows und macOS · Pre-Alpha · Projekt Nr. 004 von <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Gefällt Ihnen Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Entwicklung auf Ko-fi unterstützen" src="https://img.shields.io/badge/Entwicklung%20auf%20Ko--fi%20unterst%C3%BCtzen-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <b>Deutsch</b> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#highlights">Highlights</a> ·
  <a href="#anpassung">Anpassung</a> ·
  <a href="#my-pc-my-software">Das Projekt</a> ·
  <a href="#cajonera-073-herunterladen">Herunterladen</a> ·
  <a href="#leistung">Leistung</a> ·
  <a href="#mit-ki-installieren">Mit KI installieren</a> ·
  <a href="#manuelle-installation">Manuelle Installation</a> ·
  <a href="#tastenkürzel">Tastenkürzel</a>
</p>

**Status:** v0.8.0 bringt Tab-Leisten pro Panel, Split-Docking mit Hilfslinien, Tab-Drag zwischen Fenstern (`Ctrl+N`) und eine Korrektur für Netzwerk-Verzeichnisse. [Melden Sie ein Problem](https://github.com/javicordero/cajonera/issues/new) oder schreiben Sie mir auf [X](https://x.com/javicordero_dev).

[![Cajonera in Aktion: Ordner, die ihren Inhalt zeigen, kaskadierendes Ziehen, vier Bereiche und eine Papierkugel im Papierkorb](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[Video mit Ton herunterladen](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## Highlights

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="Ein Foto wird durch vier Ebenen kaskadierender Ordner gezogen und in einer einzigen Geste im zuletzt geöffneten abgelegt"><br><b>Dateien zwischen Ordnern und Unterordnern verschieben</b><br>Halten Sie eine Datei über einen Ordner, und seine Unterordner öffnen sich kaskadierend. Legen Sie sie in einer Geste ab, wo Sie möchten.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="Poster, Dokumente und Medien aus drei Ordnern werden in der Schublade gesammelt, eines wird entnommen und der Rest in einen vierten Ordner verschoben"><br><b>Die Schublade</b><br>Sammeln Sie Dateien aus mehreren Ordnern und kopieren oder verschieben Sie dann alle an einen Ort.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="Ordner, deren Fotos hervorschauen, wenn der Mauszeiger darüberfährt"><br><b>Ordner, die zeigen, was in ihnen steckt</b><br>Zeigen Sie darauf, und die Dateien schauen heraus.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="Drei mit einem Rahmen ausgewählte Fotos werden als Stapel in einen Ordner gezogen"><br><b>Dateien als Stapel ziehen</b><br>Wählen Sie mehrere aus und verschieben Sie alle auf einmal.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="Das Fenster wird in bis zu vier Bereiche geteilt, und Fotos werden von einem in den anderen gezogen"><br><b>Mehrere Bereiche</b><br>Einer, zwei in Spalten, zwei in Zeilen, drei oder vier. Ziehen Sie Dateien von einem in den anderen und speichern Sie Ihre Layouts.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="Ein Ordner wechselt zur Fotoansicht, scrollt durch drei Jahre und springt zu einem Monat zurück"><br><b>Fotoansicht</b><br>Ihre Bilder ohne Zuschnitt, mit einer Zeitleiste für den Sprung zu jedem Monat oder Jahr.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="Sichere Caches werden bereinigt, danach wird unter Große Elemente ein großer Download ausgewählt"><br><b>Speicherplatz freigeben</b><br>Löschen Sie sichere Caches und prüfen Sie die größten Elemente, bevor Sie etwas löschen.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="Ein Dokument wird zu einer Papierkugel zerknüllt und in einen Papierkorb geworfen"><br><b>In den Papierkorb werfen</b><br>Datei zerknüllen und den Korb treffen: herrlicher Unsinn.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="Ein Downloads-Ordner, dessen Symbole wachsen und Seite, Cover oder Einzelbild jeder Datei zeigen"><br><b>Jede Datei auf einen Blick erkennen</b><br>Sie sehen die Seite, das Cover oder das Einzelbild darin, oder ein Symbol für den Typ.</td>
  </tr>
</table>

- **Startseite**: Ein neuer Tab zeigt angeheftete Dateien und Ordner, Favoriten, Layouts, zuletzt verwendete Elemente und Laufwerke, mit einem Feld, um zu jedem Ordner zu springen.
- **Suche nach Kategorien**: ohne Index, mit Miniaturansichten und Tastaturnavigation; aktueller Ordner oder Unterordner.
- **Ein durchsuchbares Kontextmenü**: Klicken Sie mit der rechten Maustaste und tippen Sie, um eine Aktion zu finden, und heften Sie die meistgenutzten oben an.
- **Web-Lesezeichen**: Bewahren Sie Links in Sammlungen neben Ihren Ordnern auf.
- **Verbundene Geräte**: Senden Sie Dateien mit KDE Connect und durchsuchen Sie gekoppelte SFTP-Geräte, sofern verfügbar.
- **Netzwerkorte**: Öffnen Sie vorhandene Netzwerkeinhängungen des Systems und gespeicherte Windows-Verbindungen aus der Seitenleiste; Cajonera sucht keine Server und erstellt keine Verbindungen.
- **Ansichten**: Details, Liste, Symbole und Spalten, Gruppierung nach Art, Ordnergrößen, Tabs und Vorschau (`F11`). Jeder Ordner kann sich seine Ansicht und Sortierung merken und sie auf die enthaltenen Ordner anwenden (`Ctrl+Shift+S`).
- **Mehr nützliche Details**: Sehen Sie Dateiformate in den Eigenschaften, vervollständigen Sie Pfade in der Pfadleiste und passen Sie Symbole und Farben von Ordnern an.
- **Ihre eigene Symbolleiste**: Mit einem Rechtsklick legen Sie Aktionen, Reihenfolge und angezeigten Text fest.
- **Sichere Vorgänge**: Konflikte, Fortschritt, Abbruch und ein Papierkorb, aus dem Sie wiederherstellen können.
- **Passt zu Ihrem Desktop**: dunkles, helles oder Systemdesign, auf Englisch, Spanisch, Französisch, Deutsch, Italienisch, brasilianischem Portugiesisch, vereinfachtem und traditionellem Chinesisch, Japanisch und Koreanisch.

## Anpassung

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="Cajonera wechselt in den Einstellungen von Dunkel zu Hell zu Dunkelgrau; danach werden Akzentfarbe und Hintergrundtönung auf Farbrädern gewählt, ein Hintergrundbild hinzugefügt und die Fensterdeckkraft verringert"><br><b>Ganz nach Ihrem Geschmack</b><br>Wählen Sie ein helles, dunkles oder dunkelgraues Design, Ihre Akzentfarbe und Hintergrundtönung, fügen Sie ein Hintergrundbild hinzu und passen Sie die Fensterdeckkraft an, alles mit Live-Vorschau.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="Anpassen der Seitenleiste in ihrem Eigenschaftenfenster: Tags einblenden, Geräte in den unteren Bereich ziehen, Symbole und Farben auf Farbrädern wählen und Trennlinien einschalten"><br><b>Eine Seitenleiste nach Ihrer Art</b><br>Ordnen Sie Abschnitte im oberen und unteren Bereich an, wählen Sie Symbole und Farben, zeigen Sie Tags und zuletzt Verwendetes und stellen Sie die Dichte ein.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: Ein alter Computer schreibt 4 8 15 16 23 42 auf seinen Bildschirm"></a></p>

Cajonera ist Projekt **Nr. 004** von **My PC, My Software**.

Die anderen Projekte:

- **#001** [Capturador](https://github.com/javicordero/capturador): Bildschirmfotos in Serie.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminal, das beim Tippen Befehle vorschlägt.
- **#003** [Marco](https://github.com/javicordero/marco): Bildbetrachter, mit dem sich Text aus einem Foto kopieren lässt.

Die Geschichte dazu:

Ich wollte etwas entwickeln, konnte mich aber nicht entscheiden, was. Dann dachte ich: Warum nicht alles?

Ich begann mit einer nackten Arch-Linux-Installation und entwickelte nach und nach jede Anwendung, die ich brauchte.

[My PC, My Software entdecken →](https://mypcmysoftware.com/en/)

## Cajonera 0.8.0 herunterladen

Linux benötigt glibc 2.35 oder neuer (Ubuntu 22.04 oder neuer). Das Windows-Installationsprogramm gilt pro Benutzer und ist nicht signiert, daher kann SmartScreen warnen.

| Plattform | Direkter Download |
| --- | --- |
| Windows x64 | [Installationsprogramm (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paket (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paket (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [Installation pro Benutzer (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (experimentell) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (experimentell) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [Versionshinweise](docs/release-notes-0.8.0.md)

Tests auf einem echten KDE-Plasma-Desktop und auf weiteren Windows-Rechnern stehen noch aus: Jede Rückmeldung hilft.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#cajonera-073-herunterladen), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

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

## Leistung

Cajonera ist in Rust auf Basis von [Rune](https://github.com/anomalyco/rune) geschrieben, ohne eingebetteten Browser. Große Ordner werden fortlaufend geladen, und die Ansichten zeichnen nur, was sichtbar ist.

**Windows 11 · Desktop-PC · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Messwert | Ergebnis |
| :--- | ---: |
| Erstes Bild (Median, 6 Starts) | **0,23 s** |
| Speicher im Leerlauf | **115 MiB** |
| Speicher mit 10.000 Einträgen | **121 MiB** |
| CPU im Leerlauf | **0,1 %** eines Kerns |

Das sind Demoszenen, keine echten Ordner, auf einem schnellen Rechner: Das Referenz-Notebook (HP Pavilion 15) wurde noch nicht gemessen. [Methode und Details](docs/performance.md).

## Mit KI installieren

Um unter Linux aus dem Quellcode zu installieren, fügen Sie diesen Block in einen Agenten mit Terminalzugriff ein.

```text
Installiere Cajonera für meinen Linux-Benutzer aus dem öffentlichen Repository
https://github.com/javicordero/cajonera (v0.8.0).
Prüfe die Voraussetzungen in docs/install.md: rustup wählt Rust 1.100.1
aus rust-toolchain.toml, und Linux benötigt libxkbcommon, wayland und
einen funktionierenden Vulkan-Treiber. Verwende eine saubere Kopie und
kein sudo. Brich im Stammverzeichnis des Repositorys ab, wenn ein
Schritt fehlschlägt:
cargo build --release --locked -p cajonera
./packaging/install.sh
Prüfe die ausführbare Datei und den Desktop-Eintrag:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Sag mir, wie ich es öffne oder was fehlt.
```

## Manuelle Installation

Führen Sie mit einem Linux-Paket aus den [Downloads](#cajonera-073-herunterladen) den Befehl für Ihre Distribution aus. Das `.rpm` ist nicht signiert:

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

Um es selbst zu kompilieren:

Sie benötigen [rustup](https://rustup.rs/) (das Repository legt Rust **1.100.1** fest), Git und unter Linux `libxkbcommon`, `wayland` und einen funktionierenden Vulkan-Treiber. Mit `ffprobe` und `pdfinfo` im PATH zeigen die Eigenschaften zusätzliche Medien- und PDF-Details.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installiert nach ~/.local
```

Unter Windows x64 ist die ausführbare Datei `target\release\cajonera.exe`. Zum Erstellen der Pakete siehe [Paketierung](packaging/README.md).

## Tastenkürzel

| Aktion | Tasten |
| --- | --- |
| Neuer Tab / Tab schließen | `Ctrl+T` / `Ctrl+W` |
| Tab nach links / rechts verschieben | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Neues Fenster | `Ctrl+N` |
| Nach rechts / unten teilen | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 vertikale, 2 horizontale, 3 oder 4 Bereiche | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Bereich 1–4 aktivieren / Bereich schließen | `Alt+1…4` / `Alt+Shift+W` |
| Ort bearbeiten / suchen | `Ctrl+L` / `Ctrl+F` |
| Unterordner durchsuchen | `Ctrl+Shift+F` |
| Versteckte Dateien | `Ctrl+H` |
| Vorschau / Eigenschaften | `F11` / `Alt+Enter` |
| Terminal hier / Einstellungen | `F4` / `Ctrl+,` |

[Alle Tastenkürzel](docs/shortcuts.md).

## Dokumentation und Datenschutz

Cajonera kennt keine Konten und keine Telemetrie. Einstellungen, Sitzung und Miniaturansichten bleiben auf Ihrem Computer, gelöschte Dateien kommen in den Papierkorb des Systems und die Suche führt keinen Index.

[Installation](docs/install.md) · [Kompilieren](docs/build.md) · [Funktionen](docs/features.md) · [Architektur](docs/architecture.md) · [Gestaltung](docs/design.md) · [Leistung](docs/performance.md) · [MIT-Lizenz](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
