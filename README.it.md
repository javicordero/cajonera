<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Gestore di file nativo per Linux, Windows e macOS · Pre-alpha · Progetto n. 004 di <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Linux · 0.15.1" src="https://img.shields.io/badge/Linux-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Windows x64 · 0.15.1" src="https://img.shields.io/badge/Windows_x64-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.1.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Ti piace Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Sostieni lo sviluppo su Ko-fi" src="https://img.shields.io/badge/Sostieni%20lo%20sviluppo%20su%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <b>Italiano</b> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#funzioni">Funzioni</a> ·
  <a href="#prestazioni">Prestazioni</a> ·
  <a href="#personalizzazione">Personalizzazione</a> ·
  <a href="#scarica">Scarica</a> ·
  <a href="#installazione">Installazione</a> ·
  <a href="#scorciatoie">Scorciatoie</a> ·
  <a href="#my-pc-my-software">Il progetto</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera in azione: file raccolti nel cassetto, schede trascinate in riquadri divisi, cartelle che lasciano intravedere il contenuto, sei temi e una palla di carta nel cestino"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ Guarda il video con l’audio</b></a> · 2:06 · 1080p60 · 30 MB</p>

**Stato:** la v0.15.1 è una pre-alpha. Monta remoti rclone dalla nuova sezione Cloud nella barra laterale, proteggi i file nelle Cartelle Segrete con CipherNest, usa i menu di servizio KDE/KIO su Linux e ordina o personalizza le cartelle in più modi. [Apri una segnalazione](https://github.com/javicordero/cajonera/issues/new) o scrivimi su [X](https://x.com/javicordero_dev).

## Funzioni

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="File da Gennaio, Ritratti e Design lasciati nel cassetto e copiati insieme in Selezione"><br><b>Il cassetto</b><br>Prendi file da cartelle diverse, continua a navigare con il cassetto aperto, poi copiali o spostali tutti in un unico posto.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="Schede trascinate di lato, in basso e in alto fino a formare quattro riquadri, e una copiata tenendo premuto Ctrl"><br><b>Schede che diventano riquadri</b><br>Trascina una scheda su un bordo qualsiasi e si aggancia lì, fino a quattro riquadri con le proprie schede. Tieni premuto <code>Ctrl</code> per copiarla.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="Una foto tenuta sopra una cartella: le sottocartelle si aprono una dopo l’altra finché viene rilasciata tre livelli più in basso"><br><b>Cartelle a cascata</b><br>Tieni un file sopra una cartella e le sue sottocartelle si aprono in sequenza. Rilascialo in profondità quanto vuoi, con un solo trascinamento.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="Ctrl+P dalla cartella Design: digitando Luna compare una foto salvata in Archivio, Agosto, e ci si arriva subito"><br><b>Cerca in tutto il PC con <code>Ctrl+P</code></b><br>Ovunque ti trovi, trova file e cartelle in qualsiasi punto del computer e ti ci porta.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J apre la tavolozza: digitando split r la finestra si divide e digitando photos cambia la vista"><br><b>Qualsiasi azione con <code>Ctrl+J</code></b><br>Scrivi cosa vuoi fare, come dividere il pannello, ordinare per dimensione o creare una cartella, e premi <code>Invio</code>. Ti mostra anche la scorciatoia.</td>
  </tr>
</table>

## Prestazioni

Cajonera è scritto in Rust su [Rune](https://github.com/anomalyco/rune), senza browser incorporato. Le cartelle grandi si caricano progressivamente, le viste disegnano solo ciò che è visibile e cache e processi ausiliari rilasciano la memoria appena restano inattivi.

**Tempo fino alla comparsa della finestra.** Meno di 50 ms, sia con la cartella vuota sia con un milione di file.

<p align="center"><img src="docs/assets/performance/window-it.webp" width="100%" alt="Tempo fino alla comparsa della finestra. Cartella vuota: Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, Esplora file 357 ms. 1.000 file: Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, Esplora file 375 ms. 10.000 file: Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, Esplora file 398 ms. 100.000 file: Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, Esplora file 615 ms. 1.000.000 di file: Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, Esplora file 2.692 ms. 2.000 foto: Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, Esplora file 428 ms"></p>

**Durata delle operazioni sui file.** 20.000 file spostati in 4,02 s. Esplora file impiega 70,06 s. Cajonera arriva prima anche nell’eliminare e nello spostare nel cestino. Con il motore in sviluppo, non ancora pubblicato, arriva prima anche nel copiare 10.001 e 20.011 file piccoli (preliminare).

<p align="center"><img src="docs/assets/performance/file-operations-it.webp" width="100%" alt="Durata delle operazioni sui file. Spostare 20.000 file vuoti: Cajonera 4,02 s, RustyFiles 8,95 s, Arke 14,63 s, Esplora file 70,06 s. Eliminare 20.011 file senza cestino: Cajonera 0,66 s, Arke 0,77 s, RustyFiles 0,88 s, Esplora file 7,46 s. Spostare 20.011 file nel cestino: Cajonera 0,24 s, RustyFiles 0,25 s, Arke 0,35 s, Esplora file 3,02 s. Copiare un file da 2 GB*: RustyFiles 0,43 s, Cajonera 0,45 s, Esplora file 0,48 s, Arke non confrontabile. Copiare 10.001 file piccoli*: Cajonera 1,29 s, RustyFiles 1,43 s, Esplora file 18,98 s, Arke non confrontabile. Copiare 20.011 file piccoli*: Cajonera 2,72 s, RustyFiles 3,10 s, Arke 3,57 s, Esplora file 43,69 s"></p>

**Tempo per estrarre ed elencare.** Uno ZIP con 10.019 file in 1,28 s. Esplora file impiega 28,62 s. Cajonera arriva prima anche con 7z ed elenca un milione di file in mezzo secondo. Con il motore in sviluppo elenca e ordina 100.000 file in 29,1 ms, anche qui prima (preliminare).

<p align="center"><img src="docs/assets/performance/archives-it.webp" width="100%" alt="Tempo per estrarre ed elencare. Estrarre uno ZIP con 10.019 file: Cajonera 1,28 s, RustyFiles 1,62 s, Arke 7,11 s, Esplora file 28,62 s. Estrarre un 7z con 10.000 file: Cajonera 2,03 s, RustyFiles 2,24 s. Elencare e ordinare 100.000 file*: Cajonera 29,1 ms, RustyFiles 34,1 ms, Arke 51,7 ms. Elencare e ordinare 1.000.000 di file: Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · SSD NVMe · Microsoft Defender attivo

I grafici sono una selezione dei test. [Metodo e dettagli](docs/performance.md). \* [Cosa cambia nel motore e i suoi limiti](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### Altre funzioni

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z aperto come una cartella, estratto in Picks da una finestra di Cajonera e la cartella Portraits compressa in RAR"><br><b>Il tuo programma di compressione, dentro il gestore di file</b><br>Apri ZIP, 7z, RAR e TAR come una cartella qualsiasi, estrai dove vuoi e comprimi in sei formati. Senza installare altri programmi.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Due foto scelte dentro Cats.7z ed estratte da sole"><br><b>Estrai solo ciò che ti serve</b><br>Entra nell’archivio, scegli qualche file ed estrai solo quelli.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="La cartella Portraits compressa con un altro nome, in 7z e al livello massimo"><br><b>Comprimi a modo tuo</b><br>Scegli nome, formato e livello: veloce, normale o massimo. Usa tutti i core del processore tranne uno.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="Una scheda trascinata fuori dalla finestra diventa una nuova finestra e poi torna indietro"><br><b>Schede tra finestre</b><br>Trascinane una fuori e si apre in una finestra propria. Riportala indietro quando vuoi.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="Tre foto trascinate in pila, cambiando scheda prima di rilasciarle"><br><b>Trascina i file in pila</b><br>Spostane diversi insieme e cambia scheda senza lasciarli.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="Cartelle da cui spuntano le foto al passaggio del cursore"><br><b>Cartelle che mostrano cosa contengono</b><br>Passa sopra una cartella e i suoi file fanno capolino, senza aprirla.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="La barra spaziatrice apre una foto e poi un file di testo in anteprima rapida"><br><b>Anteprima rapida</b><br>Premi <code>Spazio</code> per guardare una foto o leggere un file di testo, e di nuovo per chiudere.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="Una frase selezionata e copiata da una nota nell’anteprima, poi una foto ingrandita e trascinata per esplorarla"><br><b>Copia testo, ingrandisci le foto e spostati al loro interno, senza aprire nulla</b><br>Premi <code>Spazio</code>, seleziona ciò che ti serve e copialo. Nelle foto, ingrandisci con <code>Ctrl</code> + rotellina e trascina per spostarti.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="Anteprima rapida con codice Rust colorato e numeri di riga, una tabella CSV con intestazione fissa e passaggio al testo semplice, un albero JSON comprimibile e un avviso di errore per un JSON non valido"><br><b>Codice, tabelle CSV, alberi JSON e audio o video direttamente nell’anteprima</b><br>Leggi il codice con colori di sintassi e numeri di riga, sfoglia CSV e TSV come tabelle, esplora il JSON ad albero con segnalazione degli errori e riproduci audio o video nell’anteprima rapida.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="La vista Foto con immagini panoramiche, verticali e quadrate, scorrendo tra i mesi"><br><b>Vista Foto</b><br>Ogni immagine intera, senza ritagli, con una cronologia per saltare a qualsiasi mese.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="Icone che si ingrandiscono e mostrano la copertina di un PDF, un foglio di calcolo, una foto, un fotogramma di un video e la copertina di un libro"><br><b>Riconosci ogni file a colpo d’occhio</b><br>La pagina, la copertina o il fotogramma che contiene, oppure un’icona per il suo tipo. <code>Ctrl</code> + rotella cambia la dimensione.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="Libera spazio trova due copie della stessa foto e ne seleziona una"><br><b>Libera spazio</b><br>Svuota le cache sicure, controlla i file più pesanti e trova i duplicati. Una copia resta sempre.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="Uno schizzo accartocciato in una palla di carta che tocca il ferro ed entra nel cestino"><br><b>Lancia nel Cestino</b><br>Accartoccia il file e fai canestro. Gloriosamente inutile.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="Una copia si mette in pausa quando USB Drive si scollega, attende nel Centro attività e nella barra di stato, poi riprende da sola fino al termine"><br><b>Copie che aspettano</b><br>Se un disco o una condivisione di rete si scollega durante la copia, l’operazione si ferma senza fallire file dopo file e riprende da sola appena torna lo stesso disco.</td>
  </tr>
</table>

## Personalizzazione

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="La stessa finestra in viola, rosa chiaro, verde, azzurro, pesca chiaro e mezzanotte"><br><b>I tuoi colori</b><br>Scuro, chiaro o grigio, con il colore di evidenziazione, la tinta dello sfondo, un’immagine e l’opacità.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="Ricorda qui mantiene una cartella in foto e un’altra in elenco"><br><b>A ogni cartella la sua vista</b><br>Qui le foto, lì un elenco. Ricorda vista e ordine e può applicarli alle cartelle interne.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="Una cartella fissata nella Pagina iniziale e un blocco nascosto mostrato di nuovo"><br><b>Una pagina iniziale tua</b><br>Elementi fissati, preferiti, layout, recenti, dischi ed etichette in ogni nuova scheda. Sposta o nascondi ogni blocco.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="Si digita nel menu contestuale per trovare Aggiungi al cassetto e la si fissa in alto"><br><b>Un menu con ricerca</b><br>Fai clic destro, digita per trovare un’azione e fissa quelle che usi di più.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="Il pulsante Condividi trascinato nella barra degli strumenti"><br><b>La tua barra degli strumenti</b><br>Scegli i pulsanti, il loro ordine e quali mostrano il testo.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="La scorciatoia per cercare in tutto il PC cambia da Ctrl+P a Ctrl+K"><br><b>Le tue scorciatoie</b><br>Cambia i tasti di ogni azione dalle Impostazioni.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="Una cartella colorata di rosa, un’altra con un gatto come icona e un file con un’etichetta"><br><b>Colori, icone ed etichette</b><br>Colora una cartella, usa un’immagine come icona ed etichetta i tuoi file.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="Le icone delle sezioni della barra laterale passano dal viola all’arancione su una ruota dei colori"><br><b>Una barra laterale a modo tuo</b><br>Disponi le sezioni in due pannelli e scegli icone, colori e densità.</td>
  </tr>
</table>

## E molto altro

**Navigare e trovare**

- **Quattro viste:** dettagli, elenco, icone e colonne, con le dimensioni delle cartelle e i file nascosti (`Ctrl+H`).
- **Filtri:** per tipo, data e dimensione, e puoi salvare quelli che ripeti.
- **Ricerca in una cartella:** mentre scrivi, con o senza sottocartelle (`Ctrl+Shift+F`).
- **Pannello di anteprima:** immagine, testo e dettagli del file selezionato (`F11`).
- **Layout salvati:** riapri il tuo insieme di riquadri e cartelle quando ti serve.
- **Sessione:** si riapre con le stesse schede e gli stessi riquadri. `Ctrl+Alt+W` recupera una scheda chiusa.
- **Segnalibri web:** conserva i link in raccolte accanto alle tue cartelle.

**Lavorare con i file**

- **Annulla e ripeti:** `Ctrl+Z` e `Ctrl+Shift+Z`, con una cronologia (`Ctrl+Alt+Z`).
- **Copie sotto controllo:** avanzamento, annullamento e una scelta per ogni conflitto: ignora, rinomina, mantieni entrambi, unisci o sostituisci.
- **Incolla immagini:** `Ctrl+V` salva uno screenshot o un’immagine copiata come PNG nella cartella corrente.
- **Archivi:** sfoglia `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (e `.iso` quando `bsdtar` è disponibile) come cartelle di sola lettura, apri i file al loro interno, estrai in sicurezza con un selettore di cartelle integrato e comprimi in parallelo in ZIP, tar.gz, tar.xz, tar.zst, 7z e RAR.
- **Cestino:** guarda cosa contiene e ripristinalo.
- **Proprietà:** dimensioni su disco, permessi, dettagli di foto, video e PDF, e SHA-256.

**Il tuo computer e oltre**

- **Unità:** lo spazio libero a colpo d’occhio. Su Linux, le monti ed espelli dalla barra laterale.
- **Rete:** apre le cartelle di rete già montate nel sistema (SMB, NFS, SSHFS, WebDAV) e le connessioni memorizzate da Windows. Su Windows e Linux può anche connettersi a server SMB, WebDAV e SFTP e cercare server SMB su richiesta.
- **Telefoni:** invia file con KDE Connect e sfoglia i dispositivi associati, su Linux.
- **Il tuo sistema:** apri con qualsiasi app, un terminale nella cartella (`F4`) e Cajonera come gestore di file predefinito, se vuoi.
- **Dieci lingue:** inglese, spagnolo, francese, tedesco, italiano, portoghese brasiliano, cinese semplificato e tradizionale, giapponese e coreano.

## Scarica

**Cajonera 0.15.1**

Linux richiede glibc 2.35 o successiva (Ubuntu 22.04 o più recente). Il programma di installazione per Windows è per singolo utente e non è firmato, quindi SmartScreen potrebbe mostrare un avviso. È in corso la richiesta della firma gratuita di SignPath Foundation: [Code signing policy](docs/code-signing-policy.md) (in inglese).

| Piattaforma | Download diretto |
| --- | --- |
| Windows x64 | [Programma di installazione (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Pacchetto (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera_0.15.1-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Pacchetto (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera-0.15.1-1.x86_64.rpm) |
| Linux x86_64 | [Installazione per utente (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.AppImage) |
| macOS · Apple Silicon (sperimentale) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-arm64.zip) |
| macOS · Intel (sperimentale) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-x86_64.zip) |

Le versioni ZIP portatili per Windows si estraggono in una cartella scrivibile. Lascia `portable.txt` accanto all’eseguibile per salvare impostazioni, stato e cache in `data/`; rimuovendolo si torna a `%APPDATA%` e `%LOCALAPPDATA%` senza migrare i dati. Per aggiornare, scarica un nuovo ZIP e conserva `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.1/SHA256SUMS) · [Note di rilascio](docs/release-notes-0.15.1.md)

Deve ancora essere provato su un vero desktop KDE Plasma e su altri computer Windows: ogni segnalazione è utile.

## Installazione

Su Windows, apri il programma di installazione. Su Linux, esegui il comando della tua distribuzione accanto al pacchetto scaricato (il file `.rpm` non è firmato):

```sh
sudo apt install ./cajonera_0.15.1-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.1-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.1-1.x86_64.rpm      # openSUSE
```

Su NixOS, o su un altro Linux con i flake di Nix attivati:

```sh
nix run github:javicordero/cajonera
```

Vedi [Installare Cajonera](docs/install.md#nix-flake) per `nix build`, `nix develop` e il modulo NixOS. Cajonera non è in nixpkgs.

<details>
<summary><b>macOS (sperimentale)</b></summary>

Il supporto per macOS è sperimentale su Apple Silicon (`aarch64`) e Intel (`x86_64`). Usa il rendering Metal e le scorciatoie native con `⌘`. La vista Cestino integrata legge `~/.Trash`; offre anche un collegamento diretto alle impostazioni di privacy per l’Accesso completo al disco e il Finder come alternativa. Cajonera può mostrare gli elementi nel Finder, aprire Terminale ed esplorare i volumi esterni.

Prendi lo ZIP per il tuo Mac dai [download](#scarica), aprilo e sposta `Cajonera.app` in `~/Applications`. Apple non ha verificato l’app, quindi macOS la blocca la prima volta: dopo aver provato ad aprirla, vai in **Impostazioni di Sistema → Privacy e sicurezza** e premi **Apri comunque**.

Puoi anche compilarla dal codice sorgente e creare lo ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Installala per l’utente corrente in `~/Applications`. Il programma di installazione chiede conferma, con `[y/N]` (No) come valore predefinito, prima di cambiare il gestore di file predefinito; crea un backup automatico e può ripristinare il Finder in modo pulito:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.1-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

Il bundle ha solo una firma ad hoc provvisoria: non ha firma Developer ID né notarizzazione. L’app non si aggiorna da sola: scarica il nuovo ZIP di ogni versione.

</details>

<details>
<summary><b>Compilare dal codice sorgente</b></summary>

Ti servono [rustup](https://rustup.rs/) (il repository fissa Rust **1.100.1**), Git e, su Linux, `libxkbcommon`, `wayland` e un driver Vulkan funzionante. Con `ffprobe` e `pdfinfo` nel PATH, le Proprietà mostrano dettagli aggiuntivi su contenuti multimediali e PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installa in ~/.local
```

Su Windows x64 l’eseguibile è `target\release\cajonera.exe`. Per creare i pacchetti, vedi [Pacchettizzazione](packaging/README.md).

</details>

<details>
<summary><b>Installare con l’IA</b></summary>

Per installare dal codice sorgente su Linux, incolla questo blocco in un agente con accesso al terminale.

```text
Installa Cajonera per il mio utente Linux dal repository pubblico
https://github.com/javicordero/cajonera (v0.15.1).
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

</details>

## Scorciatoie

| Azione | Tasti |
| --- | --- |
| Nuova scheda / chiudi scheda | `Ctrl+T` / `Ctrl+W` |
| Sposta scheda a sinistra / destra | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nuova finestra | `Ctrl+N` |
| Dividi a destra / in basso | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticali, 2 orizzontali, 3 o 4 riquadri | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Vai al riquadro 1–4 / chiudi riquadro | `Alt+1…4` / `Alt+Shift+W` |
| Cerca in tutto il PC | `Ctrl+P` |
| Trovare ed eseguire qualsiasi azione | `Ctrl+J` |
| Modifica posizione / cerca | `Ctrl+L` / `Ctrl+F` |
| Cerca nelle sottocartelle | `Ctrl+Shift+F` |
| File nascosti | `Ctrl+H` |
| Anteprima rapida | `Spazio` |
| Annulla / ripeti | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Anteprima / proprietà | `F11` / `Alt+Enter` |
| Terminale qui / impostazioni | `F4` / `Ctrl+,` |

[Tutte le scorciatoie](docs/shortcuts.md).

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

## Documentazione e privacy

Cajonera non ha account né telemetria. Impostazioni, sessione e miniature restano sul tuo computer e i file eliminati vanno nel Cestino di sistema. `Ctrl+P` conserva in locale un indice dei nomi di file e cartelle, mai del loro contenuto. Ricorda lì anche ciò che apri di più, per mostrarlo prima; puoi disattivarlo o cancellarlo nelle impostazioni.

[Installazione](docs/install.md) · [Compilazione](docs/build.md) · [Funzioni](docs/features.md) · [Architettura](docs/architecture.md) · [Design](docs/design.md) · [Prestazioni](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [Licenza MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
