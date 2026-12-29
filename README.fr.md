<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Chaque dossier dans son tiroir.</strong></p>

<p align="center">Gestionnaire de fichiers natif pour Linux, Windows et macOS · Pré-alpha · Projet nº 004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera vous plaît ?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Soutenir le développement sur Ko-fi" src="https://img.shields.io/badge/Soutenir%20le%20d%C3%A9veloppement%20sur%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <b>Français</b> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#points-forts">Points forts</a> ·
  <a href="#personnalisation">Personnalisation</a> ·
  <a href="#my-pc-my-software">Le projet</a> ·
  <a href="#télécharger-cajonera-073">Télécharger</a> ·
  <a href="#performances">Performances</a> ·
  <a href="#installer-avec-lia">Installer avec l’IA</a> ·
  <a href="#installation-manuelle">Installation manuelle</a> ·
  <a href="#raccourcis">Raccourcis</a>
</p>

**État :** la v0.8.0 ajoute des barres d’onglets par panneau, l’ancrage en panneaux divisés avec guides, le glisser-déposer d’onglets entre fenêtres (`Ctrl+N`) et un correctif pour les listes réseau. [Ouvrez un ticket](https://github.com/javicordero/cajonera/issues/new) ou écrivez-moi sur [X](https://x.com/javicordero_dev).

[![Cajonera en action : des dossiers qui laissent entrevoir leur contenu, un glisser en cascade, quatre volets et une boule de papier dans la corbeille](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[Télécharger la vidéo avec le son](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 Mo

## Points forts

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="Une photo glissée à travers quatre niveaux de dossiers en cascade et déposée dans le dernier ouvert, en un seul geste"><br><b>Déplacez des fichiers entre les dossiers et leurs sous-dossiers</b><br>Maintenez un fichier sur un dossier et ses sous-dossiers s’ouvrent en cascade. Déposez-le où vous voulez, en un seul geste.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="Des affiches, documents et médias de trois dossiers réunis dans le tiroir, l’un retiré et le reste déplacé vers un quatrième dossier"><br><b>Le tiroir</b><br>Réunissez des fichiers de plusieurs dossiers, puis copiez-les ou déplacez-les tous au même endroit.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="Des dossiers qui laissent entrevoir leurs photos au passage du curseur"><br><b>Des dossiers qui montrent ce qu’ils contiennent</b><br>Survolez-les et leurs fichiers dépassent.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="Trois photos sélectionnées avec un cadre et glissées en pile dans un dossier"><br><b>Glissez les fichiers en pile</b><br>Sélectionnez-en plusieurs et déplacez-les d’un coup.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="La fenêtre divisée jusqu’à quatre volets et des photos glissées de l’un à l’autre"><br><b>Plusieurs volets</b><br>Un, deux en colonnes, deux en lignes, trois ou quatre. Glissez des fichiers de l’un à l’autre et enregistrez vos dispositions.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="Un dossier qui passe à la vue Photos, parcourt trois années et revient à un mois précis"><br><b>Vue Photos</b><br>Vos images sans recadrage, avec une chronologie pour aller à n’importe quel mois ou année.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="Nettoyage de caches sûrs, puis choix d’un gros téléchargement dans Éléments volumineux"><br><b>Libérer de l’espace</b><br>Effacez les caches sûrs et examinez les éléments les plus lourds avant de supprimer quoi que ce soit.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="Un document froissé en boule de papier et lancé dans une corbeille"><br><b>Lancer dans la corbeille</b><br>Froissez le fichier et marquez le panier : une glorieuse bêtise.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="Un dossier Téléchargements dont les icônes grandissent pour montrer la page, la pochette ou l’image de chaque fichier"><br><b>Reconnaissez chaque fichier d’un coup d’œil</b><br>Voyez la page, la pochette ou l’image qu’il contient, ou une icône de son type.</td>
  </tr>
</table>

- **Accueil** : un nouvel onglet affiche vos fichiers et dossiers épinglés, favoris, dispositions, éléments récents et disques, avec un champ pour aller à n’importe quel dossier.
- **Recherche par catégorie** : sans index, avec miniatures et navigation au clavier ; dossier actuel ou sous-dossiers.
- **Un menu contextuel avec recherche** : faites un clic droit et tapez pour trouver une action, et épinglez en haut celles que vous utilisez le plus.
- **Marque-pages web** : gardez des liens en collections à côté de vos dossiers.
- **Appareils connectés** : envoyez des fichiers avec KDE Connect et parcourez les appareils SFTP associés lorsqu’ils sont disponibles.
- **Emplacements réseau** : ouvrez depuis la barre latérale les montages réseau existants et les connexions Windows mémorisées ; Cajonera ne recherche pas de serveurs et ne crée pas de connexions.
- **Vues** : détails, liste, icônes et colonnes, groupement par type, taille des dossiers, onglets et aperçu (`F11`). Chaque dossier peut mémoriser son affichage et son tri, et les appliquer aux dossiers qu’il contient (`Ctrl+Shift+S`).
- **Plus de détails utiles** : consultez les formats de fichiers dans Propriétés, complétez les chemins depuis le fil d’Ariane et personnalisez les icônes et couleurs des dossiers.
- **Votre barre d’outils** : faites un clic droit dessus pour choisir ses actions, leur ordre et celles qui affichent du texte.
- **Opérations sûres** : conflits, progression, annulation et une corbeille d’où l’on peut restaurer.
- **S’adapte à votre bureau** : thème sombre, clair ou du système, en anglais, espagnol, français, allemand, italien, portugais du Brésil, chinois simplifié et traditionnel, japonais et coréen.

## Personnalisation

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="Cajonera passant du thème sombre au clair puis au gris foncé dans Paramètres, choix d’une couleur d’accentuation et d’une teinte de fond sur des roues chromatiques, ajout d’une image de fond et baisse de l’opacité de la fenêtre"><br><b>À votre goût</b><br>Choisissez un thème clair, sombre ou gris foncé, votre couleur d’accentuation et la teinte de fond, ajoutez une image de fond et réglez l’opacité de la fenêtre, le tout avec un aperçu en direct.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="Personnalisation de la barre latérale dans sa fenêtre de propriétés : affichage des Étiquettes, déplacement des Périphériques vers le panneau inférieur, choix d’icônes et de couleurs, et activation des séparateurs de sections"><br><b>Une barre latérale à votre façon</b><br>Répartissez les sections entre les panneaux supérieur et inférieur, choisissez leurs icônes et couleurs, affichez les étiquettes et les éléments récents, et réglez la densité.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software : un ordinateur ancien qui écrit 4 8 15 16 23 42 sur son écran"></a></p>

Cajonera est le projet **nº 004** de **My PC, My Software**.

Les autres projets :

- **#001** [Capturador](https://github.com/javicordero/capturador): Captures d’écran par lots.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminal qui suggère des commandes pendant la saisie.
- **#003** [Marco](https://github.com/javicordero/marco): Visionneuse d’images qui permet de copier le texte d’une photo.

Voici l’histoire :

J’avais envie de créer quelque chose, sans arriver à décider quoi. Puis je me suis dit : pourquoi pas tout ?

Je suis parti d’une installation nue d’Arch Linux et j’ai commencé à créer chaque application dont j’avais besoin.

[Découvrir My PC, My Software →](https://mypcmysoftware.com/en/)

## Télécharger Cajonera 0.8.0

Linux nécessite glibc 2.35 ou une version ultérieure (Ubuntu 22.04 ou plus récent). L’installateur Windows est propre à l’utilisateur et non signé : SmartScreen peut donc afficher un avertissement.

| Plateforme | Téléchargement direct |
| --- | --- |
| Windows x64 | [Installateur (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paquet (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paquet (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [Installation par utilisateur (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (expérimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (expérimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [Notes de version](docs/release-notes-0.8.0.md)

Il reste à le tester sur un vrai bureau KDE Plasma et sur davantage de machines Windows : tout retour est utile.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#télécharger-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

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

## Performances

Cajonera est écrit en Rust avec [Rune](https://github.com/anomalyco/rune), sans navigateur embarqué. Les grands dossiers se chargent au fil de l’eau et les vues ne dessinent que ce qui est visible.

**Windows 11 · ordinateur de bureau · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Mesure | Résultat |
| :--- | ---: |
| Première image (médiane, 6 lancements) | **0,23 s** |
| Mémoire au repos | **115 MiB** |
| Mémoire avec 10 000 éléments | **121 MiB** |
| Processeur au repos | **0,1 %** d’un cœur |

Ce sont des scènes de démonstration, pas de vrais dossiers, sur une machine rapide : l’ordinateur portable de référence (HP Pavilion 15) n’a pas encore été mesuré. [Méthode et détails](docs/performance.md).

## Installer avec l’IA

Pour installer depuis les sources sous Linux, collez ce bloc dans un agent ayant accès au terminal.

```text
Installe Cajonera pour mon utilisateur Linux depuis le dépôt public
https://github.com/javicordero/cajonera (v0.8.0).
Vérifie les prérequis dans docs/install.md : rustup sélectionne Rust 1.100.1
depuis rust-toolchain.toml, et Linux a besoin de libxkbcommon, wayland et
d’un pilote Vulkan fonctionnel. Utilise une copie propre et pas sudo.
Depuis la racine du dépôt, arrête-toi si une étape échoue :
cargo build --release --locked -p cajonera
./packaging/install.sh
Vérifie l’exécutable et l’entrée de bureau :
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Dis-moi comment l’ouvrir ou ce qui manque.
```

## Installation manuelle

Avec un paquet Linux de la section [Télécharger](#télécharger-cajonera-073), exécutez la commande de votre distribution. Le `.rpm` n’est pas signé :

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

Pour le compiler vous-même :

Il vous faut [rustup](https://rustup.rs/) (le dépôt fixe Rust **1.100.1**), Git et, sous Linux, `libxkbcommon`, `wayland` et un pilote Vulkan fonctionnel. Avec `ffprobe` et `pdfinfo` dans le PATH, Propriétés affiche davantage de détails sur les médias et les PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installe dans ~/.local
```

Sous Windows x64, l’exécutable est `target\release\cajonera.exe`. Pour créer les paquets, consultez [Empaquetage](packaging/README.md).

## Raccourcis

| Action | Touches |
| --- | --- |
| Nouvel onglet / fermer l’onglet | `Ctrl+T` / `Ctrl+W` |
| Déplacer l’onglet à gauche / à droite | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nouvelle fenêtre | `Ctrl+N` |
| Diviser à droite / vers le bas | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticaux, 2 horizontaux, 3 ou 4 volets | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Activer le volet 1–4 / fermer le volet | `Alt+1…4` / `Alt+Shift+W` |
| Modifier l’emplacement / rechercher | `Ctrl+L` / `Ctrl+F` |
| Rechercher dans les sous-dossiers | `Ctrl+Shift+F` |
| Fichiers masqués | `Ctrl+H` |
| Aperçu / propriétés | `F11` / `Alt+Enter` |
| Terminal ici / paramètres | `F4` / `Ctrl+,` |

[Tous les raccourcis](docs/shortcuts.md).

## Documentation et confidentialité

Cajonera n’a ni comptes ni télémétrie. Les paramètres, la session et les miniatures restent sur votre ordinateur, les fichiers supprimés vont dans la corbeille du système et la recherche ne conserve aucun index.

[Installation](docs/install.md) · [Compilation](docs/build.md) · [Fonctionnalités](docs/features.md) · [Architecture](docs/architecture.md) · [Conception](docs/design.md) · [Performances](docs/performance.md) · [Licence MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
