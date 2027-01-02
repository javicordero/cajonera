<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Gestionnaire de fichiers natif pour Linux, Windows et macOS · Pré-alpha · Projet nº 004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Linux · 0.15.0" src="https://img.shields.io/badge/Linux-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="Windows x64 · 0.15.0" src="https://img.shields.io/badge/Windows_x64-0.15.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Cajonera vous plaît ?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Soutenir le développement sur Ko-fi" src="https://img.shields.io/badge/Soutenir%20le%20d%C3%A9veloppement%20sur%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <b>Français</b> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#fonctionnalités">Fonctionnalités</a> ·
  <a href="#performances">Performances</a> ·
  <a href="#personnalisation">Personnalisation</a> ·
  <a href="#télécharger">Télécharger</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#raccourcis">Raccourcis</a> ·
  <a href="#my-pc-my-software">Le projet</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera en action : des fichiers réunis dans le tiroir, des onglets glissés en volets divisés, des dossiers qui laissent entrevoir leur contenu, six thèmes et une boule de papier dans la corbeille"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ Voir la vidéo avec le son</b></a> · 2:06 · 1080p60 · 30 Mo</p>

**État :** la v0.15.0 est une pré-alpha. Montez des distants rclone depuis la nouvelle section Cloud de la barre latérale, protégez vos fichiers dans des dossiers secrets CipherNest, utilisez les menus de service KDE/KIO sous Linux et triez ou personnalisez vos dossiers plus finement. [Ouvrez un ticket](https://github.com/javicordero/cajonera/issues/new) ou écrivez-moi sur [X](https://x.com/javicordero_dev).

## Fonctionnalités

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="Des fichiers de Janvier, Portraits et Design déposés dans le tiroir puis copiés ensemble dans Sélection"><br><b>Le tiroir</b><br>Ramassez des fichiers dans différents dossiers, continuez à naviguer avec le tiroir ouvert, puis copiez-les ou déplacez-les tous au même endroit.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="Des onglets glissés sur le côté, en bas et en haut pour former quatre volets, et l’un d’eux copié en maintenant Ctrl"><br><b>Des onglets qui deviennent des volets</b><br>Glissez un onglet vers un bord et il s’y ancre, jusqu’à quatre volets avec leurs propres onglets. Maintenez <code>Ctrl</code> pour le copier.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="Une photo maintenue sur un dossier : ses sous-dossiers s’ouvrent les uns après les autres jusqu’à ce qu’elle soit déposée trois niveaux plus bas"><br><b>Dossiers en cascade</b><br>Maintenez un fichier sur un dossier et ses sous-dossiers s’ouvrent à la suite. Déposez-le aussi loin que vous voulez, en un seul geste.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="Ctrl+P depuis le dossier Design : en tapant Luna, une photo rangée dans Archives, Août apparaît et on y accède directement"><br><b>Cherchez sur tout le PC avec <code>Ctrl+P</code></b><br>Où que vous soyez, il trouve les fichiers et les dossiers partout sur l’ordinateur et vous y emmène.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J ouvre la palette : taper split r divise la fenêtre et taper photos change la vue"><br><b>Toutes les actions avec <code>Ctrl+J</code></b><br>Tapez ce que vous voulez faire, comme diviser le panneau, trier par taille ou créer un dossier, puis appuyez sur <code>Entrée</code>. Le raccourci s’affiche à côté.</td>
  </tr>
</table>

## Performances

Cajonera est écrit en Rust avec [Rune](https://github.com/anomalyco/rune), sans navigateur embarqué. Les grands dossiers se chargent au fil de l’eau, les vues ne dessinent que ce qui est visible et les caches ainsi que les processus auxiliaires libèrent la mémoire dès qu’ils sont inactifs.

**Temps d’apparition de la fenêtre.** Moins de 50 ms, que le dossier soit vide ou contienne un million de fichiers.

<p align="center"><img src="docs/assets/performance/window-fr.webp" width="100%" alt="Temps d’apparition de la fenêtre. Dossier vide : Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, Explorateur 357 ms. 1 000 fichiers : Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, Explorateur 375 ms. 10 000 fichiers : Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, Explorateur 398 ms. 100 000 fichiers : Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, Explorateur 615 ms. 1 000 000 de fichiers : Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, Explorateur 2 692 ms. 2 000 photos : Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, Explorateur 428 ms"></p>

**Durée des opérations sur les fichiers.** 20 000 fichiers déplacés en 4,02 s. L’Explorateur met 70,06 s. Cajonera arrive aussi en tête pour effacer et mettre à la corbeille. Avec le moteur en développement, pas encore publié, il arrive aussi en tête pour copier 10 001 et 20 011 petits fichiers (préliminaire).

<p align="center"><img src="docs/assets/performance/file-operations-fr.webp" width="100%" alt="Durée des opérations sur les fichiers. Déplacer 20 000 fichiers vides : Cajonera 4,02 s, RustyFiles 8,95 s, Arke 14,63 s, Explorateur 70,06 s. Effacer 20 011 fichiers sans corbeille : Cajonera 0,66 s, Arke 0,77 s, RustyFiles 0,88 s, Explorateur 7,46 s. Mettre 20 011 fichiers à la corbeille : Cajonera 0,24 s, RustyFiles 0,25 s, Arke 0,35 s, Explorateur 3,02 s. Copier un fichier de 2 Go* : RustyFiles 0,43 s, Cajonera 0,45 s, Explorateur 0,48 s, Arke non comparable. Copier 10 001 petits fichiers* : Cajonera 1,29 s, RustyFiles 1,43 s, Explorateur 18,98 s, Arke non comparable. Copier 20 011 petits fichiers* : Cajonera 2,72 s, RustyFiles 3,10 s, Arke 3,57 s, Explorateur 43,69 s"></p>

**Temps d’extraction et de listage.** Un ZIP de 10 019 fichiers en 1,28 s. L’Explorateur met 28,62 s. Cajonera arrive aussi en tête avec 7z et liste un million de fichiers en une demi-seconde. Avec le moteur en développement, il liste et trie 100 000 fichiers en 29,1 ms, là aussi en tête (préliminaire).

<p align="center"><img src="docs/assets/performance/archives-fr.webp" width="100%" alt="Temps d’extraction et de listage. Extraire un ZIP de 10 019 fichiers : Cajonera 1,28 s, RustyFiles 1,62 s, Arke 7,11 s, Explorateur 28,62 s. Extraire un 7z de 10 000 fichiers : Cajonera 2,03 s, RustyFiles 2,24 s. Lister et trier 100 000 fichiers* : Cajonera 29,1 ms, RustyFiles 34,1 ms, Arke 51,7 ms. Lister et trier 1 000 000 de fichiers : Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · SSD NVMe · Microsoft Defender actif

Les graphiques sont une sélection des tests. [Méthode et détails](docs/performance.md). \* [Ce qui change dans le moteur et ses limites](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### Plus de fonctionnalités

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z ouvert comme un dossier, extrait dans Picks depuis une fenêtre de Cajonera, puis le dossier Portraits compressé en RAR"><br><b>Votre outil de compression, dans l’explorateur</b><br>Ouvrez les ZIP, 7z, RAR et TAR comme n’importe quel dossier, extrayez où vous voulez et compressez en six formats. Sans installer d’autre programme.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Deux photos choisies dans Cats.7z et extraites seules"><br><b>Ne sortez que ce qu’il vous faut</b><br>Entrez dans l’archive, choisissez quelques fichiers et n’extrayez que ceux-là.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="Le dossier Portraits compressé sous un autre nom, en 7z et au niveau maximum"><br><b>Compressez à votre façon</b><br>Choisissez le nom, le format et le niveau : rapide, normal ou maximum. Tous les cœurs du processeur sauf un sont utilisés.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="Un onglet glissé hors de la fenêtre devient une nouvelle fenêtre, puis revient"><br><b>Des onglets entre les fenêtres</b><br>Sortez-en un et il s’ouvre dans sa propre fenêtre. Ramenez-le quand vous voulez.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="Trois photos glissées en pile, avec changement d’onglet avant de les déposer"><br><b>Glissez les fichiers en pile</b><br>Déplacez-en plusieurs à la fois et changez d’onglet sans les lâcher.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="Des dossiers dont les photos dépassent au passage du curseur"><br><b>Des dossiers qui montrent ce qu’ils contiennent</b><br>Survolez un dossier et ses fichiers dépassent, sans l’ouvrir.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="La barre d’espace ouvre une photo puis un fichier texte en aperçu rapide"><br><b>Aperçu rapide</b><br>Appuyez sur <code>Espace</code> pour voir une photo ou lire un fichier texte, et de nouveau pour fermer.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="Une phrase sélectionnée et copiée depuis une note dans l’aperçu, puis une photo agrandie que l’on fait glisser pour s’y déplacer"><br><b>Copiez du texte, zoomez et déplacez-vous dans les photos, sans rien ouvrir</b><br>Appuyez sur <code>Espace</code>, sélectionnez ce qu’il vous faut et copiez-le. Dans les photos, zoomez avec <code>Ctrl</code> + molette et faites glisser pour vous déplacer.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="Aperçu rapide affichant du code Rust coloré avec numéros de ligne, un tableau CSV avec en-tête fixe et bascule texte brut, un arbre JSON repliable et un bandeau d’erreur sur un JSON invalide"><br><b>Code, tableaux CSV, arbres JSON et audio ou vidéo dans l’aperçu</b><br>Lisez le code avec coloration et numéros de ligne, parcourez les CSV et TSV en tableau, explorez le JSON en arbre avec repérage des erreurs et lisez l’audio ou la vidéo dans l’aperçu rapide.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="La vue Photos avec des images panoramiques, verticales et carrées, en faisant défiler les mois"><br><b>Vue Photos</b><br>Chaque image en entier, sans recadrage, avec une chronologie pour aller à n’importe quel mois.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="Des icônes qui grandissent pour montrer la couverture d’un PDF, une feuille de calcul, une photo, une image de vidéo et une couverture de livre"><br><b>Reconnaissez chaque fichier d’un coup d’œil</b><br>La page, la couverture ou l’image qu’il contient, ou une icône de son type. <code>Ctrl</code> + molette change la taille.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="Libérer de l’espace trouve deux copies de la même photo et en sélectionne une"><br><b>Libérer de l’espace</b><br>Effacez les caches sûrs, examinez les fichiers les plus lourds et trouvez les doublons. Une copie reste toujours.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="Un croquis froissé en boule de papier qui touche l’arceau et tombe dans la corbeille"><br><b>Lancer dans la corbeille</b><br>Froissez le fichier et marquez le panier. Une glorieuse bêtise.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="Une copie se met en pause lorsque USB Drive est déconnecté, attend dans le Centre de tâches et la barre d’état, puis reprend automatiquement"><br><b>Des copies qui attendent</b><br>Si un disque ou un partage réseau se déconnecte en cours de copie, l’opération se met en pause sans échouer fichier par fichier et reprend toute seule dès que le même disque revient.</td>
  </tr>
</table>

## Personnalisation

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="La même fenêtre en violet, rose clair, vert, bleu clair, pêche claire et minuit"><br><b>Vos couleurs</b><br>Sombre, clair ou gris, avec votre couleur d’accentuation, votre teinte de fond, une image et l’opacité.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="Mémoriser ici garde un dossier en photos et un autre en liste"><br><b>À chaque dossier sa vue</b><br>Des photos ici, une liste là. Il retient la vue et l’ordre, et peut les appliquer aux dossiers qu’il contient.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="Un dossier épinglé à l’Accueil et un bloc masqué réaffiché"><br><b>Votre page d’accueil</b><br>Éléments épinglés, favoris, dispositions, récents, disques et étiquettes dans chaque nouvel onglet. Déplacez ou masquez chaque bloc.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="On tape dans le menu contextuel pour trouver Ajouter au tiroir, puis on l’épingle en haut"><br><b>Un menu avec recherche</b><br>Faites un clic droit, tapez pour trouver une action et épinglez celles que vous utilisez le plus.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="Le bouton Partager glissé dans la barre d’outils"><br><b>Votre barre d’outils</b><br>Choisissez ses boutons, leur ordre et ceux qui affichent du texte.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="Le raccourci de recherche sur tout le PC passe de Ctrl+P à Ctrl+K"><br><b>Vos raccourcis</b><br>Changez les touches de chaque action dans les Paramètres.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="Un dossier peint en rose, un autre avec un chat pour icône et un fichier avec une étiquette"><br><b>Couleurs, icônes et étiquettes</b><br>Colorez un dossier, donnez-lui une image comme icône et étiquetez vos fichiers.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="Les icônes des sections de la barre latérale passent du violet à l’orange sur une roue chromatique"><br><b>Une barre latérale à votre façon</b><br>Répartissez ses sections en deux panneaux et choisissez leurs icônes, leurs couleurs et la densité.</td>
  </tr>
</table>

## Et bien plus encore

**Parcourir et trouver**

- **Quatre vues :** détails, liste, icônes et colonnes, avec la taille des dossiers et les fichiers masqués (`Ctrl+H`).
- **Filtres :** par type, date et taille, et vous pouvez enregistrer ceux que vous répétez.
- **Recherche dans un dossier :** au fil de la saisie, avec ou sans les sous-dossiers (`Ctrl+Shift+F`).
- **Panneau d’aperçu :** image, texte et informations du fichier sélectionné (`F11`).
- **Dispositions enregistrées :** rouvrez votre ensemble de volets et de dossiers quand vous en avez besoin.
- **Session :** l’application rouvre avec les mêmes onglets et volets. `Ctrl+Alt+W` rouvre un onglet fermé.
- **Marque-pages web :** gardez des liens en collections à côté de vos dossiers.

**Travailler avec les fichiers**

- **Annuler et rétablir :** `Ctrl+Z` et `Ctrl+Shift+Z`, avec un historique (`Ctrl+Alt+Z`).
- **Copies sous contrôle :** progression, annulation et un choix à chaque conflit : ignorer, renommer, conserver les deux, fusionner ou remplacer.
- **Coller des images :** `Ctrl+V` enregistre une capture d’écran ou une image copiée en PNG dans le dossier actuel.
- **Archives :** parcourez les fichiers `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (et `.iso` lorsque `bsdtar` est disponible) comme des dossiers en lecture seule, ouvrez les fichiers qu’ils contiennent, extrayez en toute sécurité avec un sélecteur de dossiers intégré et compressez en parallèle en ZIP, tar.gz, tar.xz, tar.zst, 7z et RAR.
- **Corbeille :** voyez ce qu’elle contient et restaurez-le.
- **Propriétés :** taille sur le disque, autorisations, informations sur les photos, vidéos et PDF, et SHA-256.

**Votre ordinateur et au-delà**

- **Disques :** l’espace libre en un coup d’œil. Sous Linux, montez-les et éjectez-les depuis la barre latérale.
- **Réseau :** ouvre les dossiers réseau déjà montés sur votre système (SMB, NFS, SSHFS, WebDAV) et les connexions mémorisées par Windows. Sous Windows et Linux, il peut aussi se connecter à des serveurs SMB, WebDAV et SFTP, et rechercher des serveurs SMB à votre demande.
- **Téléphones :** envoie des fichiers avec KDE Connect et parcourt les appareils associés, sous Linux.
- **Votre système :** ouvrez avec n’importe quelle application, lancez un terminal dans le dossier (`F4`) et, si vous le souhaitez, faites de Cajonera votre gestionnaire de fichiers par défaut.
- **Dix langues :** anglais, espagnol, français, allemand, italien, portugais du Brésil, chinois simplifié et traditionnel, japonais et coréen.

## Télécharger

**Cajonera 0.15.0**

Linux nécessite glibc 2.35 ou une version ultérieure (Ubuntu 22.04 ou plus récent). L’installateur Windows est propre à l’utilisateur et non signé : SmartScreen peut donc afficher un avertissement. Une signature gratuite par SignPath Foundation est en cours de demande : [Code signing policy](docs/code-signing-policy.md) (en anglais).

| Plateforme | Téléchargement direct |
| --- | --- |
| Windows x64 | [Installateur (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paquet (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera_0.15.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paquet (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/cajonera-0.15.0-1.x86_64.rpm) |
| Linux x86_64 | [Installation par utilisateur (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-x86_64.AppImage) |
| macOS · Apple Silicon (expérimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-arm64.zip) |
| macOS · Intel (expérimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.0/Cajonera-0.15.0-macos-x86_64.zip) |

Les versions ZIP portables pour Windows s’extraient dans un dossier accessible en écriture. Laissez `portable.txt` à côté de l’exécutable pour enregistrer les paramètres, l’état et le cache dans `data/` ; le supprimer fait revenir à `%APPDATA%` et `%LOCALAPPDATA%` sans migrer les données. Pour mettre à jour, téléchargez un nouveau ZIP et conservez `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.0/SHA256SUMS) · [Notes de version](docs/release-notes-0.15.0.md)

Il reste à le tester sur un vrai bureau KDE Plasma et sur davantage de machines Windows : tout retour est utile.

## Installation

Sous Windows, ouvrez l’installateur. Sous Linux, exécutez la commande de votre distribution à côté du paquet téléchargé (le `.rpm` n’est pas signé) :

```sh
sudo apt install ./cajonera_0.15.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.0-1.x86_64.rpm      # openSUSE
```

Sous NixOS, ou sous un autre Linux avec les flakes Nix activés :

```sh
nix run github:javicordero/cajonera
```

Voir [Installer Cajonera](docs/install.md#nix-flake) pour `nix build`, `nix develop` et le module NixOS. Cajonera n’est pas dans nixpkgs.

<details>
<summary><b>macOS (expérimental)</b></summary>

La prise en charge de macOS est expérimentale sur Apple Silicon (`aarch64`) et Intel (`x86_64`). Elle utilise le rendu Metal et les raccourcis natifs avec `⌘`. La vue Corbeille intégrée lit `~/.Trash` ; elle propose aussi un accès direct aux réglages de confidentialité pour l’Accès complet au disque et un repli vers le Finder. Cajonera peut afficher des éléments dans le Finder, ouvrir le Terminal et parcourir les volumes externes.

Récupérez le ZIP de votre Mac dans les [téléchargements](#télécharger), ouvrez-le et déplacez `Cajonera.app` dans `~/Applications`. Apple n’a pas vérifié l’application, donc macOS la bloque la première fois : après avoir essayé de l’ouvrir, allez dans **Réglages Système → Confidentialité et sécurité** et cliquez sur **Ouvrir quand même**.

Vous pouvez aussi la compiler depuis les sources et créer le ZIP :

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Installez-la pour l’utilisateur actuel dans `~/Applications`. L’installateur demande confirmation, avec `[y/N]` (Non) par défaut, avant de changer le gestionnaire de fichiers par défaut ; il crée une sauvegarde automatique et peut restaurer proprement le Finder :

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

Le bundle n’a qu’une signature ad hoc provisoire : il n’a ni signature Developer ID ni notarisation. L’application ne se met pas à jour toute seule : téléchargez le nouveau ZIP de chaque version.

</details>

<details>
<summary><b>Compiler depuis les sources</b></summary>

Il vous faut [rustup](https://rustup.rs/) (le dépôt fixe Rust **1.100.1**), Git et, sous Linux, `libxkbcommon`, `wayland` et un pilote Vulkan fonctionnel. Avec `ffprobe` et `pdfinfo` dans le PATH, Propriétés affiche davantage de détails sur les médias et les PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installe dans ~/.local
```

Sous Windows x64, l’exécutable est `target\release\cajonera.exe`. Pour créer les paquets, consultez [Empaquetage](packaging/README.md).

</details>

<details>
<summary><b>Installer avec l’IA</b></summary>

Pour installer depuis les sources sous Linux, collez ce bloc dans un agent ayant accès au terminal.

```text
Installe Cajonera pour mon utilisateur Linux depuis le dépôt public
https://github.com/javicordero/cajonera (v0.15.0).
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

</details>

## Raccourcis

| Action | Touches |
| --- | --- |
| Nouvel onglet / fermer l’onglet | `Ctrl+T` / `Ctrl+W` |
| Déplacer l’onglet à gauche / à droite | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nouvelle fenêtre | `Ctrl+N` |
| Diviser à droite / vers le bas | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticaux, 2 horizontaux, 3 ou 4 volets | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Activer le volet 1–4 / fermer le volet | `Alt+1…4` / `Alt+Shift+W` |
| Chercher sur tout le PC | `Ctrl+P` |
| Trouver et lancer une action | `Ctrl+J` |
| Modifier l’emplacement / rechercher | `Ctrl+L` / `Ctrl+F` |
| Rechercher dans les sous-dossiers | `Ctrl+Shift+F` |
| Fichiers masqués | `Ctrl+H` |
| Aperçu rapide | `Espace` |
| Annuler / rétablir | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Aperçu / propriétés | `F11` / `Alt+Enter` |
| Terminal ici / paramètres | `F4` / `Ctrl+,` |

[Tous les raccourcis](docs/shortcuts.md).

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

## Documentation et confidentialité

Cajonera n’a ni comptes ni télémétrie. Les paramètres, la session et les miniatures restent sur votre ordinateur, et les fichiers supprimés vont dans la corbeille du système. `Ctrl+P` conserve un index local des noms de fichiers et de dossiers, jamais de leur contenu. Il y retient aussi ce que vous ouvrez le plus, pour l’afficher en premier ; vous pouvez le désactiver ou l’effacer dans les paramètres.

[Installation](docs/install.md) · [Compilation](docs/build.md) · [Fonctionnalités](docs/features.md) · [Architecture](docs/architecture.md) · [Conception](docs/design.md) · [Performances](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [Licence MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
