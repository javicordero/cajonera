<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Ogni cartella nel suo cassetto.</strong></p>

<p align="center">Gestore di file nativo per Linux, Windows e macOS · Pre-alpha · Progetto n. 004 di <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Ti piace Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Sostieni lo sviluppo su Ko-fi" src="https://img.shields.io/badge/Sostieni%20lo%20sviluppo%20su%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <b>Italiano</b> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#in-evidenza">In evidenza</a> ·
  <a href="#personalizzazione">Personalizzazione</a> ·
  <a href="#my-pc-my-software">Il progetto</a> ·
  <a href="#scarica-cajonera-073">Scarica</a> ·
  <a href="#prestazioni">Prestazioni</a> ·
  <a href="#installare-con-lia">Installare con l’IA</a> ·
  <a href="#installazione-manuale">Installazione manuale</a> ·
  <a href="#scorciatoie">Scorciatoie</a>
</p>

**Stato:** la v0.8.0 aggiunge barre delle schede per pannello, aggancio in pannelli divisi con guide, trascinamento delle schede tra finestre (`Ctrl+N`) e una correzione per gli elenchi di rete. [Apri una segnalazione](https://github.com/javicordero/cajonera/issues/new) o scrivimi su [X](https://x.com/javicordero_dev).

[![Cajonera in azione: cartelle che lasciano intravedere il contenuto, un trascinamento a cascata, quattro riquadri e una palla di carta nel cestino](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[Scarica il video con l’audio](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## In evidenza

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="Una foto trascinata attraverso quattro livelli di cartelle a cascata e rilasciata nell’ultima aperta con un solo gesto"><br><b>Sposta i file tra le cartelle e le loro sottocartelle</b><br>Tieni un file sopra una cartella e le sue sottocartelle si aprono a cascata. Rilascialo dove vuoi, con un solo gesto.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="Locandine, documenti e contenuti multimediali di tre cartelle raccolti nel cassetto; uno viene estratto e gli altri spostati in una quarta cartella"><br><b>Il cassetto</b><br>Raccogli file da più cartelle, poi copiali o spostali tutti in un unico posto.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="Cartelle da cui spuntano le foto al passaggio del cursore"><br><b>Cartelle che mostrano cosa contengono</b><br>Passaci sopra e i file fanno capolino.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="Tre foto selezionate con un riquadro e trascinate in pila dentro una cartella"><br><b>Trascina i file in pila</b><br>Selezionane diversi e spostali tutti insieme.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="La finestra divisa in un massimo di quattro riquadri, con foto trascinate da uno all’altro"><br><b>Più riquadri</b><br>Uno, due in colonna, due in riga, tre o quattro. Trascina i file da uno all’altro e salva i tuoi layout.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="Una cartella passa alla vista Foto, scorre tre anni e torna a un mese preciso"><br><b>Vista Foto</b><br>Le tue immagini senza ritagli, con una cronologia per saltare a qualsiasi mese o anno.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="Pulizia delle cache sicure e poi scelta di un download grande in Elementi pesanti"><br><b>Libera spazio</b><br>Svuota le cache sicure e controlla gli elementi più pesanti prima di eliminare qualcosa.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="Un documento accartocciato in una palla di carta e lanciato in un cestino"><br><b>Lancia nel Cestino</b><br>Accartoccia il file e fai canestro: gloriosamente inutile.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="Una cartella Download le cui icone crescono fino a mostrare la pagina, la copertina o il fotogramma di ogni file"><br><b>Riconosci ogni file a colpo d’occhio</b><br>Vedi la pagina, la copertina o il fotogramma che contiene, oppure un’icona per il suo tipo.</td>
  </tr>
</table>

- **Pagina iniziale**: una nuova scheda mostra file e cartelle fissati, preferiti, layout, elementi recenti e dischi, con un campo per andare a qualsiasi cartella.
- **Ricerca per categoria**: senza indice, con miniature e navigazione da tastiera; cartella corrente o sottocartelle.
- **Un menu contestuale con ricerca**: fai clic destro e digita per trovare un’azione, e fissa in alto quelle che usi di più.
- **Segnalibri web**: conserva i link in raccolte accanto alle tue cartelle.
- **Dispositivi connessi**: invia file con KDE Connect e sfoglia i dispositivi SFTP associati, quando disponibili.
- **Posizioni di rete**: apri dalla barra laterale i montaggi di rete già presenti nel sistema e le connessioni memorizzate da Windows; Cajonera non rileva server né crea connessioni.
- **Viste**: dettagli, elenco, icone e colonne, raggruppamento per tipo, dimensioni delle cartelle, schede e anteprima (`F11`). Ogni cartella può ricordare vista e ordinamento, e applicarli alle cartelle interne (`Ctrl+Shift+S`).
- **Altri dettagli utili**: vedi i formati dei file nelle Proprietà, usa il completamento nella barra del percorso e personalizza icone e colori delle cartelle.
- **La tua barra degli strumenti**: fai clic destro per scegliere le azioni, il loro ordine e quali mostrano il testo.
- **Operazioni sicure**: conflitti, avanzamento, annullamento e un Cestino da cui puoi ripristinare.
- **Si adatta al tuo desktop**: tema scuro, chiaro o di sistema, in inglese, spagnolo, francese, tedesco, italiano, portoghese brasiliano, cinese semplificato e tradizionale, giapponese e coreano.

## Personalizzazione

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="Cajonera passa da scuro a chiaro a grigio scuro nelle Impostazioni; poi si scelgono il colore di evidenziazione e la tinta dello sfondo sulle ruote dei colori, si aggiunge un’immagine di sfondo e si riduce l’opacità della finestra"><br><b>Rendilo tuo</b><br>Scegli un tema chiaro, scuro o grigio scuro, il colore di evidenziazione e la tinta dello sfondo, aggiungi un’immagine di sfondo e regola l’opacità della finestra, il tutto con anteprima dal vivo.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="Personalizzazione della barra laterale nella finestra delle proprietà: si mostrano le Etichette, si trascinano i Dispositivi nel pannello inferiore, si scelgono icone e colori sulle ruote dei colori e si attivano i divisori tra le sezioni"><br><b>Una barra laterale a modo tuo</b><br>Disponi le sezioni nei pannelli superiore e inferiore, scegli icone e colori, mostra etichette e recenti e imposta la densità.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: un vecchio computer scrive 4 8 15 16 23 42 sullo schermo"></a></p>

Cajonera è il progetto **n. 004** di **My PC, My Software**.

Gli altri progetti:

- **#001** [Capturador](https://github.com/javicordero/capturador): Screenshot in serie.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminale che suggerisce comandi mentre scrivi.
- **#003** [Marco](https://github.com/javicordero/marco): Visualizzatore di immagini che ti permette di copiare il testo da una foto.

Ecco la storia:

Volevo creare qualcosa, ma non riuscivo a decidere cosa. Poi ho pensato: perché non tutto?

Sono partito da un’installazione essenziale di Arch Linux e ho iniziato a creare ogni app che mi serviva.

[Scopri My PC, My Software →](https://mypcmysoftware.com/en/)

## Scarica Cajonera 0.8.0

Linux richiede glibc 2.35 o successiva (Ubuntu 22.04 o più recente). Il programma di installazione per Windows è per singolo utente e non è firmato, quindi SmartScreen potrebbe mostrare un avviso.

| Piattaforma | Download diretto |
| --- | --- |
| Windows x64 | [Programma di installazione (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Pacchetto (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Pacchetto (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [Installazione per utente (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (sperimentale) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (sperimentale) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [Note di rilascio](docs/release-notes-0.8.0.md)

Deve ancora essere provato su un vero desktop KDE Plasma e su altri computer Windows: ogni segnalazione è utile.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#scarica-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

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

## Prestazioni

Cajonera è scritto in Rust su [Rune](https://github.com/anomalyco/rune), senza browser incorporato. Le cartelle grandi si caricano progressivamente e le viste disegnano solo ciò che è visibile.

**Windows 11 · desktop · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Misura | Risultato |
| :--- | ---: |
| Primo fotogramma (mediana, 6 avvii) | **0,23 s** |
| Memoria a riposo | **115 MiB** |
| Memoria con 10.000 elementi | **121 MiB** |
| CPU a riposo | **0,1%** di un core |

Sono scene dimostrative, non cartelle reali, su una macchina veloce: il portatile di riferimento (HP Pavilion 15) non è ancora stato misurato. [Metodo e dettagli](docs/performance.md).

## Installare con l’IA

Per installare dal codice sorgente su Linux, incolla questo blocco in un agente con accesso al terminale.

```text
Installa Cajonera per il mio utente Linux dal repository pubblico
https://github.com/javicordero/cajonera (v0.8.0).
Controlla i requisiti in docs/install.md: rustup seleziona Rust 1.100.1
da rust-toolchain.toml e Linux richiede libxkbcommon, wayland e un
driver Vulkan funzionante. Usa una copia pulita e non usare sudo.
Dalla radice del repository, fermati se un passaggio non riesce:
cargo build --release --locked -p cajonera
./packaging/install.sh
Controlla l’eseguibile e la voce del desktop:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Dimmi come aprirlo o che cosa manca.
```

## Installazione manuale

Con un pacchetto Linux tra i [download](#scarica-cajonera-073), esegui il comando per la tua distribuzione. Il file `.rpm` non è firmato:

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

Per compilarlo da te:

Ti servono [rustup](https://rustup.rs/) (il repository fissa Rust **1.100.1**), Git e, su Linux, `libxkbcommon`, `wayland` e un driver Vulkan funzionante. Con `ffprobe` e `pdfinfo` nel PATH, le Proprietà mostrano dettagli aggiuntivi su contenuti multimediali e PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installa in ~/.local
```

Su Windows x64 l’eseguibile è `target\release\cajonera.exe`. Per creare i pacchetti, vedi [Pacchettizzazione](packaging/README.md).

## Scorciatoie

| Azione | Tasti |
| --- | --- |
| Nuova scheda / chiudi scheda | `Ctrl+T` / `Ctrl+W` |
| Sposta scheda a sinistra / destra | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nuova finestra | `Ctrl+N` |
| Dividi a destra / in basso | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticali, 2 orizzontali, 3 o 4 riquadri | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Vai al riquadro 1–4 / chiudi riquadro | `Alt+1…4` / `Alt+Shift+W` |
| Modifica posizione / cerca | `Ctrl+L` / `Ctrl+F` |
| Cerca nelle sottocartelle | `Ctrl+Shift+F` |
| File nascosti | `Ctrl+H` |
| Anteprima / proprietà | `F11` / `Alt+Enter` |
| Terminale qui / impostazioni | `F4` / `Ctrl+,` |

[Tutte le scorciatoie](docs/shortcuts.md).

## Documentazione e privacy

Cajonera non ha account né telemetria. Impostazioni, sessione e miniature restano sul tuo computer, i file eliminati vanno nel Cestino di sistema e la ricerca non conserva alcun indice.

[Installazione](docs/install.md) · [Compilazione](docs/build.md) · [Funzioni](docs/features.md) · [Architettura](docs/architecture.md) · [Design](docs/design.md) · [Prestazioni](docs/performance.md) · [Licenza MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
