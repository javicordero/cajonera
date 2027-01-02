<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Nativer Dateimanager für Linux, Windows und macOS · Pre-Alpha · Projekt Nr. 004 von <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Linux · 0.15.0" src="https://img.shields.io/badge/Linux-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Windows x64 · 0.15.0" src="https://img.shields.io/badge/Windows_x64-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Gefällt Ihnen Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Entwicklung auf Ko-fi unterstützen" src="https://img.shields.io/badge/Entwicklung%20auf%20Ko--fi%20unterst%C3%BCtzen-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <b>Deutsch</b> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#funktionen">Funktionen</a> ·
  <a href="#leistung">Leistung</a> ·
  <a href="#anpassung">Anpassung</a> ·
  <a href="#herunterladen">Herunterladen</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#tastenkürzel">Tastenkürzel</a> ·
  <a href="#my-pc-my-software">Das Projekt</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera in Aktion: in der Schublade gesammelte Dateien, in geteilte Bereiche gezogene Tabs, Ordner, die ihren Inhalt zeigen, sechs Designs und eine Papierkugel im Papierkorb"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ Video mit Ton ansehen</b></a> · 2:06 · 1080p60 · 30 MB</p>

**Status:** v0.15.0 ist eine Pre-Alpha. Binden Sie rclone-Remotes über den neuen Cloud-Bereich in der Seitenleiste ein, schützen Sie Dateien in CipherNest-Geheimordnern, nutzen Sie KDE/KIO-Servicemenüs unter Linux und sortieren sowie personalisieren Sie Ordner noch flexibler. [Melden Sie ein Problem](https://github.com/javicordero/cajonera/issues/new) oder schreiben Sie mir auf [X](https://x.com/javicordero_dev).

## Funktionen

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="Dateien aus Januar, Porträts und Design werden in die Schublade gelegt und zusammen nach Auswahl kopiert"><br><b>Die Schublade</b><br>Sammeln Sie Dateien aus verschiedenen Ordnern, navigieren Sie bei offener Schublade weiter und kopieren oder verschieben Sie dann alle an einen Ort.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="Tabs werden zur Seite, nach unten und nach oben gezogen, bis vier Bereiche entstehen, und einer wird mit Ctrl kopiert"><br><b>Tabs, die zu Bereichen werden</b><br>Ziehen Sie einen Tab an einen beliebigen Rand und er dockt dort an, bis zu vier Bereiche mit eigenen Tabs. Mit <code>Ctrl</code> wird er kopiert.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="Ein Foto wird über einen Ordner gehalten: Die Unterordner öffnen sich nacheinander, bis es drei Ebenen tiefer abgelegt wird"><br><b>Kaskadierende Ordner</b><br>Halten Sie eine Datei über einen Ordner und seine Unterordner öffnen sich der Reihe nach. Legen Sie sie in einem einzigen Zug so tief ab, wie Sie möchten.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="Ctrl+P im Ordner Design: Beim Tippen von Luna erscheint ein Foto aus Archiv, August, und man springt direkt dorthin"><br><b>Den ganzen PC mit <code>Ctrl+P</code> durchsuchen</b><br>Egal wo Sie sind: Dateien und Ordner werden überall auf dem Computer gefunden, und Sie springen direkt dorthin.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J öffnet die Palette: split r teilt das Fenster, photos wechselt die Ansicht"><br><b>Jede Aktion mit <code>Ctrl+J</code></b><br>Tippen Sie, was Sie tun möchten, etwa den Bereich teilen, nach Größe sortieren oder einen Ordner anlegen, und drücken Sie <code>Enter</code>. Das Tastenkürzel steht gleich daneben.</td>
  </tr>
</table>

## Leistung

Cajonera ist in Rust auf Basis von [Rune](https://github.com/anomalyco/rune) geschrieben, ohne eingebetteten Browser. Große Ordner werden fortlaufend geladen, die Ansichten zeichnen nur das Sichtbare, und Caches sowie Hilfsprozesse geben Speicher im Leerlauf frei.

**Zeit, bis das Fenster erscheint.** Unter 50 ms, ob der Ordner leer ist oder eine Million Dateien enthält.

<p align="center"><img src="docs/assets/performance/window-de.webp" width="100%" alt="Zeit, bis das Fenster erscheint. Leerer Ordner: Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, Explorer 357 ms. 1.000 Dateien: Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, Explorer 375 ms. 10.000 Dateien: Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, Explorer 398 ms. 100.000 Dateien: Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, Explorer 615 ms. 1.000.000 Dateien: Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, Explorer 2.692 ms. 2.000 Fotos: Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, Explorer 428 ms"></p>

**Dauer von Dateioperationen.** 20.000 Dateien in 4,02 s verschoben. Der Explorer braucht 70,06 s. Auch beim Löschen und beim Verschieben in den Papierkorb liegt Cajonera vorn. Mit der Engine in Entwicklung, noch nicht veröffentlicht, liegt Cajonera auch beim Kopieren von 10.001 und 20.011 kleinen Dateien vorn (vorläufig).

<p align="center"><img src="docs/assets/performance/file-operations-de.webp" width="100%" alt="Dauer von Dateioperationen. 20.000 leere Dateien verschieben: Cajonera 4,02 s, RustyFiles 8,95 s, Arke 14,63 s, Explorer 70,06 s. 20.011 Dateien endgültig löschen: Cajonera 0,66 s, Arke 0,77 s, RustyFiles 0,88 s, Explorer 7,46 s. 20.011 Dateien in den Papierkorb: Cajonera 0,24 s, RustyFiles 0,25 s, Arke 0,35 s, Explorer 3,02 s. Eine 2-GB-Datei kopieren*: RustyFiles 0,43 s, Cajonera 0,45 s, Explorer 0,48 s, Arke nicht vergleichbar. 10.001 kleine Dateien kopieren*: Cajonera 1,29 s, RustyFiles 1,43 s, Explorer 18,98 s, Arke nicht vergleichbar. 20.011 kleine Dateien kopieren*: Cajonera 2,72 s, RustyFiles 3,10 s, Arke 3,57 s, Explorer 43,69 s"></p>

**Dauer beim Entpacken und Auflisten.** Ein ZIP mit 10.019 Dateien in 1,28 s. Der Explorer braucht 28,62 s. Auch bei 7z liegt Cajonera vorn und listet eine Million Dateien in einer halben Sekunde auf. Mit der Engine in Entwicklung listet und sortiert Cajonera 100.000 Dateien in 29,1 ms, ebenfalls vorn (vorläufig).

<p align="center"><img src="docs/assets/performance/archives-de.webp" width="100%" alt="Dauer beim Entpacken und Auflisten. ZIP mit 10.019 Dateien entpacken: Cajonera 1,28 s, RustyFiles 1,62 s, Arke 7,11 s, Explorer 28,62 s. 7z mit 10.000 Dateien entpacken: Cajonera 2,03 s, RustyFiles 2,24 s. 100.000 Dateien auflisten und sortieren*: Cajonera 29,1 ms, RustyFiles 34,1 ms, Arke 51,7 ms. 1.000.000 Dateien auflisten und sortieren: Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe-SSD · Microsoft Defender aktiv

Die Diagramme zeigen eine Auswahl der Tests. [Methode und Details](docs/performance.md). \* [Was sich an der Engine ändert und ihre Grenzen](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### Weitere Funktionen

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z wie ein Ordner geöffnet, aus einem Cajonera-Fenster nach Picks entpackt und der Ordner Portraits als RAR komprimiert"><br><b>Ihr Packprogramm, direkt im Dateimanager</b><br>Öffnen Sie ZIP, 7z, RAR und TAR wie jeden anderen Ordner, entpacken Sie, wohin Sie möchten, und komprimieren Sie in sechs Formate. Ohne ein weiteres Programm zu installieren.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Zwei Fotos in Cats.7z ausgewählt und einzeln entpackt"><br><b>Nur entpacken, was Sie brauchen</b><br>Öffnen Sie das Archiv, wählen Sie ein paar Dateien und entpacken Sie nur diese.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="Der Ordner Portraits unter eigenem Namen als 7z mit maximaler Stufe komprimiert"><br><b>Komprimieren, wie Sie möchten</b><br>Wählen Sie Name, Format und Stufe: schnell, normal oder maximal. Genutzt werden alle Prozessorkerne bis auf einen.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="Ein aus dem Fenster gezogener Tab wird zu einem neuen Fenster und kehrt dann zurück"><br><b>Tabs zwischen Fenstern</b><br>Ziehen Sie einen heraus und er öffnet sich in einem eigenen Fenster. Holen Sie ihn zurück, wann Sie möchten.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="Drei Fotos werden als Stapel gezogen, dabei wird vor dem Ablegen der Tab gewechselt"><br><b>Dateien als Stapel ziehen</b><br>Verschieben Sie mehrere auf einmal und wechseln Sie den Tab, ohne loszulassen.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="Ordner, deren Fotos hervorschauen, wenn der Mauszeiger darüberfährt"><br><b>Ordner, die zeigen, was in ihnen steckt</b><br>Fahren Sie über einen Ordner und seine Dateien schauen heraus, ohne ihn zu öffnen.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="Die Leertaste öffnet ein Foto und danach eine Textdatei in der Schnellvorschau"><br><b>Schnellvorschau</b><br>Mit der <code>Leertaste</code> sehen Sie ein Foto an oder lesen eine Textdatei, mit einem weiteren Druck schließen Sie sie.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="Ein Satz wird in der Vorschau einer Notiz markiert und kopiert, danach wird ein Foto vergrößert und mit der Maus verschoben"><br><b>Text kopieren, Fotos vergrößern und verschieben, ohne etwas zu öffnen</b><br>Drücken Sie die <code>Leertaste</code>, markieren Sie, was Sie brauchen, und kopieren Sie es. Fotos vergrößern Sie mit <code>Ctrl</code> + Mausrad und verschieben sie durch Ziehen.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="Schnellvorschau mit farbigem Rust-Code und Zeilennummern, einer CSV-Tabelle mit fixierter Kopfzeile und Klartext-Umschalter, einem klappbaren JSON-Baum und einer Fehleranzeige bei ungültigem JSON"><br><b>Code, CSV-Tabellen, JSON-Bäume sowie Audio und Video direkt in der Vorschau</b><br>Code mit Syntaxfarben und Zeilennummern lesen, CSV und TSV als Tabelle durchblättern, JSON als Baum mit Fehlerhinweis erkunden und Audio oder Video in der Schnellvorschau abspielen.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="Die Fotoansicht mit Panorama-, Hochformat- und quadratischen Bildern beim Scrollen durch die Monate"><br><b>Fotoansicht</b><br>Jedes Bild unbeschnitten, mit einer Zeitleiste für den Sprung zu jedem Monat.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="Symbole werden größer und zeigen das Deckblatt eines PDFs, eine Tabelle, ein Foto, ein Videobild und ein Buchcover"><br><b>Jede Datei auf einen Blick erkennen</b><br>Die Seite, das Cover oder das Einzelbild darin, oder ein Symbol für den Typ. <code>Ctrl</code> + Mausrad ändert die Größe.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="Speicherplatz freigeben findet zwei Kopien desselben Fotos und wählt eine davon aus"><br><b>Speicherplatz freigeben</b><br>Löschen Sie sichere Caches, prüfen Sie die größten Dateien und finden Sie Duplikate. Eine Kopie bleibt immer erhalten.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="Eine zu einer Papierkugel zerknüllte Skizze berührt den Rand und fällt in den Papierkorb"><br><b>In den Papierkorb werfen</b><br>Datei zerknüllen und den Korb treffen. Herrlicher Unsinn.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="Ein Kopiervorgang pausiert beim Trennen von USB Drive, wartet im Aufgabenfenster und in der Statusleiste und setzt danach automatisch fort"><br><b>Kopiervorgänge, die warten</b><br>Wird ein Laufwerk oder eine Netzwerkfreigabe mitten im Kopieren getrennt, pausiert der Vorgang ohne Datei für Datei zu scheitern und läuft automatisch weiter, sobald dasselbe Laufwerk zurückkehrt.</td>
  </tr>
</table>

## Anpassung

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="Dasselbe Fenster in Violett, Hellrosa, Grün, Hellblau, hellem Pfirsich und Mitternachtsblau"><br><b>Ihre Farben</b><br>Dunkel, hell oder grau, mit Ihrer Akzentfarbe, Hintergrundtönung, Bild und Deckkraft.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="Hier merken behält einen Ordner als Fotos und einen anderen als Liste"><br><b>Jeder Ordner mit eigener Ansicht</b><br>Hier Fotos, dort eine Liste. Ansicht und Sortierung werden gemerkt und lassen sich auf die enthaltenen Ordner anwenden.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="Ein Ordner wird an die Startseite angeheftet und ein ausgeblendeter Block wieder angezeigt"><br><b>Eine eigene Startseite</b><br>Angeheftetes, Favoriten, Layouts, zuletzt Verwendetes, Laufwerke und Tags in jedem neuen Tab. Jeden Block verschieben oder ausblenden.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="Im Kontextmenü wird getippt, um In die Schublade legen zu finden, und die Aktion oben angeheftet"><br><b>Ein durchsuchbares Menü</b><br>Rechtsklick, tippen, um eine Aktion zu finden, und die meistgenutzten anheften.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="Die Schaltfläche Teilen wird in die Symbolleiste gezogen"><br><b>Ihre eigene Symbolleiste</b><br>Wählen Sie die Schaltflächen, ihre Reihenfolge und welche Text anzeigen.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="Das Tastenkürzel für die Suche im ganzen PC wird von Ctrl+P auf Ctrl+K geändert"><br><b>Eigene Tastenkürzel</b><br>Ändern Sie in den Einstellungen die Tasten für jede Aktion.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="Ein rosa eingefärbter Ordner, ein anderer mit einer Katze als Symbol und eine Datei mit Tag"><br><b>Farben, Symbole und Tags</b><br>Färben Sie einen Ordner ein, geben Sie ihm ein Bild als Symbol und versehen Sie Dateien mit Tags.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="Die Symbole der Seitenleistenabschnitte wechseln auf einem Farbrad von Violett zu Orange"><br><b>Eine Seitenleiste nach Ihrer Art</b><br>Verteilen Sie die Abschnitte auf zwei Bereiche und wählen Sie Symbole, Farben und Dichte.</td>
  </tr>
</table>

## Und noch viel mehr

**Navigieren und finden**

- **Vier Ansichten:** Details, Liste, Symbole und Spalten, mit Ordnergrößen und versteckten Dateien (`Ctrl+H`).
- **Filter:** nach Typ, Datum und Größe, und häufig genutzte lassen sich speichern.
- **Suche im Ordner:** schon beim Tippen, mit oder ohne Unterordner (`Ctrl+Shift+F`).
- **Vorschaubereich:** Bild, Text und Angaben zur ausgewählten Datei (`F11`).
- **Gespeicherte Layouts:** öffnen Sie Ihre Zusammenstellung aus Bereichen und Ordnern, wann immer Sie sie brauchen.
- **Sitzung:** Die App öffnet sich wieder mit denselben Tabs und Bereichen. `Ctrl+Alt+W` holt einen geschlossenen Tab zurück.
- **Web-Lesezeichen:** bewahren Sie Links in Sammlungen neben Ihren Ordnern auf.

**Mit Dateien arbeiten**

- **Rückgängig und Wiederholen:** `Ctrl+Z` und `Ctrl+Shift+Z`, mit Verlauf (`Ctrl+Alt+Z`).
- **Kopieren unter Kontrolle:** Fortschritt, Abbruch und eine Wahl bei jedem Konflikt: überspringen, umbenennen, beide behalten, zusammenführen oder ersetzen.
- **Bilder einfügen:** `Ctrl+V` speichert einen Screenshot oder ein kopiertes Bild als PNG im aktuellen Ordner.
- **Archive:** durchsuchen Sie `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (und `.iso`, sofern `bsdtar` verfügbar ist) als schreibgeschützte Ordner, öffnen Sie darin enthaltene Dateien, entpacken Sie sicher mit einer integrierten Ordnerauswahl und komprimieren Sie parallel nach ZIP, tar.gz, tar.xz, tar.zst, 7z und RAR.
- **Papierkorb:** sehen Sie nach, was darin liegt, und stellen Sie es wieder her.
- **Eigenschaften:** Größe auf Datenträger, Berechtigungen, Angaben zu Fotos, Videos und PDFs sowie SHA-256.

**Ihr Computer und mehr**

- **Laufwerke:** freier Speicherplatz auf einen Blick. Unter Linux hängen Sie sie über die Seitenleiste ein und werfen sie aus.
- **Netzwerk:** öffnet bereits im System eingehängte Netzwerkordner (SMB, NFS, SSHFS, WebDAV) und die von Windows gespeicherten Verbindungen. Unter Windows und Linux kann es sich auch mit SMB-, WebDAV- und SFTP-Servern verbinden und auf Wunsch nach SMB-Servern suchen.
- **Smartphones:** sendet Dateien mit KDE Connect und durchsucht gekoppelte Geräte, unter Linux.
- **Ihr System:** mit jeder beliebigen App öffnen, ein Terminal im Ordner (`F4`) und Cajonera als Standard-Dateimanager, wenn Sie möchten.
- **Zehn Sprachen:** Englisch, Spanisch, Französisch, Deutsch, Italienisch, brasilianisches Portugiesisch, vereinfachtes und traditionelles Chinesisch, Japanisch und Koreanisch.

## Herunterladen

**Cajonera 0.15.0**

Linux benötigt glibc 2.35 oder neuer (Ubuntu 22.04 oder neuer). Das Windows-Installationsprogramm gilt pro Benutzer und ist nicht signiert, daher kann SmartScreen warnen. Eine kostenlose Signatur über die SignPath Foundation wird beantragt: [Code signing policy](docs/code-signing-policy.md) (auf Englisch).

| Plattform | Direkter Download |
| --- | --- |
| Windows x64 | [Installationsprogramm (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paket (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera_0.15.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paket (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera-0.15.0-1.x86_64.rpm) |
| Linux x86_64 | [Installation pro Benutzer (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.AppImage) |
| macOS · Apple Silicon (experimentell) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-arm64.zip) |
| macOS · Intel (experimentell) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-x86_64.zip) |

Die portablen ZIP-Versionen für Windows entpacken Sie in einen beschreibbaren Ordner. Lassen Sie `portable.txt` neben der ausführbaren Datei, damit Einstellungen, Status und Cache in `data/` gespeichert werden; ohne die Datei gelten wieder `%APPDATA%` und `%LOCALAPPDATA%`, ohne dass Daten übertragen werden. Zum Aktualisieren laden Sie ein neues ZIP herunter und behalten `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.0/SHA256SUMS) · [Versionshinweise](docs/release-notes-0.15.0.md)

Tests auf einem echten KDE-Plasma-Desktop und auf weiteren Windows-Rechnern stehen noch aus: Jede Rückmeldung hilft.

## Installation

Unter Windows öffnen Sie das Installationsprogramm. Unter Linux führen Sie den Befehl für Ihre Distribution dort aus, wo das heruntergeladene Paket liegt (das `.rpm` ist nicht signiert):

```sh
sudo apt install ./cajonera_0.15.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.0-1.x86_64.rpm      # openSUSE
```

Unter NixOS oder einem anderen Linux mit aktivierten Nix-Flakes:

```sh
nix run github:javicordero/cajonera
```

Siehe [Cajonera installieren](docs/install.md#nix-flake) für `nix build`, `nix develop` und das NixOS-Modul. Cajonera ist nicht in nixpkgs.

<details>
<summary><b>macOS (experimentell)</b></summary>

Die macOS-Unterstützung ist auf Apple Silicon (`aarch64`) und Intel (`x86_64`) experimentell. Sie nutzt Metal-Rendering und native `⌘`-Kurzbefehle. Die integrierte Papierkorbansicht liest `~/.Trash`; außerdem gibt es einen direkten Weg zu den Datenschutzeinstellungen für den Festplattenvollzugriff und den Finder als Ausweichlösung. Cajonera kann Elemente im Finder anzeigen, das Terminal öffnen und externe Volumes durchsuchen.

Laden Sie das ZIP für Ihren Mac aus den [Downloads](#herunterladen), öffnen Sie es und verschieben Sie `Cajonera.app` nach `~/Applications`. Apple hat die App nicht überprüft, daher blockiert macOS sie beim ersten Mal: Versuchen Sie, sie zu öffnen, gehen Sie dann zu **Systemeinstellungen → Datenschutz & Sicherheit** und klicken Sie auf **Dennoch öffnen**.

Sie können die App auch aus dem Quellcode bauen und das ZIP erstellen:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Installieren Sie sie für den aktuellen Benutzer in `~/Applications`. Das Installationsprogramm fragt nach, mit `[y/N]` (Nein) als Vorgabe, bevor es den Standard-Dateimanager ändert; es legt automatisch eine Sicherung an und kann den Finder sauber wiederherstellen:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

Das Bundle hat nur eine vorläufige Ad-hoc-Signatur: keine Developer-ID-Signatur und keine Notarisierung. Die App aktualisiert sich nicht selbst: Laden Sie für jede Version das neue ZIP herunter.

</details>

<details>
<summary><b>Aus dem Quellcode kompilieren</b></summary>

Sie benötigen [rustup](https://rustup.rs/) (das Repository legt Rust **1.100.1** fest), Git und unter Linux `libxkbcommon`, `wayland` und einen funktionierenden Vulkan-Treiber. Mit `ffprobe` und `pdfinfo` im PATH zeigen die Eigenschaften zusätzliche Medien- und PDF-Details.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installiert nach ~/.local
```

Unter Windows x64 ist die ausführbare Datei `target\release\cajonera.exe`. Zum Erstellen der Pakete siehe [Paketierung](packaging/README.md).

</details>

<details>
<summary><b>Mit KI installieren</b></summary>

Um unter Linux aus dem Quellcode zu installieren, fügen Sie diesen Block in einen Agenten mit Terminalzugriff ein.

```text
Installiere Cajonera für meinen Linux-Benutzer aus dem öffentlichen Repository
https://github.com/javicordero/cajonera (v0.15.0).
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

</details>

## Tastenkürzel

| Aktion | Tasten |
| --- | --- |
| Neuer Tab / Tab schließen | `Ctrl+T` / `Ctrl+W` |
| Tab nach links / rechts verschieben | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Neues Fenster | `Ctrl+N` |
| Nach rechts / unten teilen | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 vertikale, 2 horizontale, 3 oder 4 Bereiche | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Bereich 1–4 aktivieren / Bereich schließen | `Alt+1…4` / `Alt+Shift+W` |
| Den ganzen PC durchsuchen | `Ctrl+P` |
| Beliebige Aktion finden und ausführen | `Ctrl+J` |
| Ort bearbeiten / suchen | `Ctrl+L` / `Ctrl+F` |
| Unterordner durchsuchen | `Ctrl+Shift+F` |
| Versteckte Dateien | `Ctrl+H` |
| Schnellvorschau | `Leertaste` |
| Rückgängig / wiederherstellen | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Vorschau / Eigenschaften | `F11` / `Alt+Enter` |
| Terminal hier / Einstellungen | `F4` / `Ctrl+,` |

[Alle Tastenkürzel](docs/shortcuts.md).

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

## Dokumentation und Datenschutz

Cajonera kennt keine Konten und keine Telemetrie. Einstellungen, Sitzung und Miniaturansichten bleiben auf Ihrem Computer, und gelöschte Dateien kommen in den Papierkorb des Systems. `Ctrl+P` führt lokal einen Index der Datei- und Ordnernamen, nie ihrer Inhalte. Dort merkt es sich auch, was Sie am häufigsten öffnen, um es zuerst zu zeigen; das lässt sich in den Einstellungen abschalten oder löschen.

[Installation](docs/install.md) · [Kompilieren](docs/build.md) · [Funktionen](docs/features.md) · [Architektur](docs/architecture.md) · [Gestaltung](docs/design.md) · [Leistung](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT-Lizenz](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
