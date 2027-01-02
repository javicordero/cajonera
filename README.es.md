<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Gestor de archivos nativo para Linux, Windows y macOS · Pre-alfa · Proyecto #004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Linux · 0.15.1" src="https://img.shields.io/badge/Linux-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Windows x64 · 0.15.1" src="https://img.shields.io/badge/Windows_x64-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.1.md"><img alt="Pre-alfa" src="https://img.shields.io/badge/Pre--alfa-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>¿Te gusta Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Apoya su desarrollo en Ko-fi" src="https://img.shields.io/badge/Apoya%20su%20desarrollo%20en%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Español</b> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#funciones">Funciones</a> ·
  <a href="#rendimiento">Rendimiento</a> ·
  <a href="#a-tu-gusto">A tu gusto</a> ·
  <a href="#descargar">Descargar</a> ·
  <a href="#instalación">Instalación</a> ·
  <a href="#atajos">Atajos</a> ·
  <a href="#my-pc-my-software">El proyecto</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004-es.mp4"><img src="Cajonera-004-es.webp" width="100%" alt="Cajonera en acción: archivos reunidos en el cajón, pestañas arrastradas a paneles, carpetas que se asoman, seis temas y una bola de papel a la papelera"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004-es.mp4"><b>▶ Ver el vídeo con sonido</b></a> · 2:06 · 1080p60 · 31 MB</p>

**Estado:** la v0.15.1 es una pre-alfa. Monta remotos de rclone desde la nueva sección Nube de la barra lateral, protege archivos en Carpetas Secretas con CipherNest, usa menús de servicio KDE/KIO en Linux y ordena y personaliza carpetas de más formas. [Abre una incidencia](https://github.com/javicordero/cajonera/issues/new) o escríbeme en [X](https://x.com/javicordero_dev).

## Funciones

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer-es.webp" width="100%" alt="Archivos de Enero, Retratos y Diseño que se sueltan en el cajón y se copian juntos a Selección"><br><b>El cajón</b><br>Recoge archivos de carpetas distintas, sigue navegando con el cajón abierto y cópialos o muévelos todos juntos a otra.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs-es.webp" width="100%" alt="Pestañas arrastradas al lado, debajo y encima hasta formar cuatro paneles, y una copiada con Ctrl"><br><b>Pestañas que se vuelven paneles</b><br>Arrastra una pestaña a cualquier borde y se queda ahí, hasta cuatro paneles con sus propias pestañas. Con <code>Ctrl</code>, se copia.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade-es.webp" width="100%" alt="Una foto sobre una carpeta: sus subcarpetas se abren una tras otra hasta soltarla tres niveles más abajo"><br><b>Carpetas en cascada</b><br>Mantén un archivo sobre una carpeta y sus subcarpetas se abren en fila. Suéltalo tan adentro como quieras, en un solo arrastre.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search-es.webp" width="100%" alt="Ctrl+P desde la carpeta Diseño: al escribir Luna aparece una foto guardada en Archivo, Agosto, y salta hasta ella"><br><b>Busca en todo el PC con <code>Ctrl+P</code></b><br>Estés donde estés, encuentra archivos y carpetas en cualquier sitio del ordenador y te lleva hasta ellos.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette-es.webp" width="100%" alt="Ctrl+J abre la paleta: al escribir dividir se parte la ventana y al escribir fotos cambia la vista"><br><b>Cualquier acción con <code>Ctrl+J</code></b><br>Escribe lo que quieres hacer, como dividir el panel, ordenar por tamaño o crear una carpeta, y pulsa <code>Intro</code>. De paso te enseña su atajo.</td>
  </tr>
</table>

## Rendimiento

Cajonera está escrita en Rust sobre [Rune](https://github.com/anomalyco/rune), sin navegador embebido. Las carpetas grandes se listan en streaming, las vistas solo dibujan lo visible y las cachés y procesos auxiliares liberan memoria en cuanto quedan en reposo.

**Tiempo hasta que aparece la ventana.** Menos de 50 ms, tanto si la carpeta está vacía como si tiene un millón de archivos.

<p align="center"><img src="docs/assets/performance/window-es.webp" width="100%" alt="Tiempo hasta que aparece la ventana. Carpeta vacía: Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, Explorador 357 ms. 1.000 archivos: Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, Explorador 375 ms. 10.000 archivos: Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, Explorador 398 ms. 100.000 archivos: Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, Explorador 615 ms. 1.000.000 de archivos: Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, Explorador 2.692 ms. 2.000 fotos: Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, Explorador 428 ms"></p>

**Tiempo en mover, borrar y copiar.** 20.000 archivos movidos en 4,02 s. El Explorador tarda 70,06 s. Cajonera también queda primera al borrar y al enviar a la papelera. Con el motor en desarrollo, aún sin publicar, también queda primera al copiar 10.001 y 20.011 archivos pequeños (preliminar).

<p align="center"><img src="docs/assets/performance/file-operations-es.webp" width="100%" alt="Tiempo en mover, borrar y copiar. Mover 20.000 archivos vacíos: Cajonera 4,02 s, RustyFiles 8,95 s, Arke 14,63 s, Explorador 70,06 s. Borrar 20.011 archivos sin papelera: Cajonera 0,66 s, Arke 0,77 s, RustyFiles 0,88 s, Explorador 7,46 s. Enviar 20.011 archivos a la papelera: Cajonera 0,24 s, RustyFiles 0,25 s, Arke 0,35 s, Explorador 3,02 s. Copiar un archivo de 2 GB*: RustyFiles 0,43 s, Cajonera 0,45 s, Explorador 0,48 s, Arke no comparable. Copiar 10.001 archivos pequeños*: Cajonera 1,29 s, RustyFiles 1,43 s, Explorador 18,98 s, Arke no comparable. Copiar 20.011 archivos pequeños*: Cajonera 2,72 s, RustyFiles 3,10 s, Arke 3,57 s, Explorador 43,69 s"></p>

**Tiempo en extraer y listar.** Un ZIP de 10.019 archivos en 1,28 s. El Explorador tarda 28,62 s. Cajonera también queda primera con 7z y lista un millón de archivos en medio segundo. Con el motor en desarrollo, lista y ordena 100.000 archivos en 29,1 ms, también por delante (preliminar).

<p align="center"><img src="docs/assets/performance/archives-es.webp" width="100%" alt="Tiempo en extraer y listar. Extraer un ZIP de 10.019 archivos: Cajonera 1,28 s, RustyFiles 1,62 s, Arke 7,11 s, Explorador 28,62 s. Extraer un 7z de 10.000 archivos: Cajonera 2,03 s, RustyFiles 2,24 s. Listar y ordenar 100.000 archivos*: Cajonera 29,1 ms, RustyFiles 34,1 ms, Arke 51,7 ms. Listar y ordenar 1.000.000 de archivos: Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · SSD NVMe · Microsoft Defender activo

Los gráficos son una selección de las pruebas. [Método y detalle](docs/performance.md). \* [Qué cambia en el motor y sus límites](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### Más funciones

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives-es.webp" width="100%" alt="Gatos.7z abierto como una carpeta, extraído en Selección desde una ventana de Cajonera y la carpeta Retratos comprimida a RAR"><br><b>Tu compresor, dentro del explorador</b><br>Abre ZIP, 7z, RAR y TAR como una carpeta más, extrae donde quieras y comprime en seis formatos. Sin instalar otro programa.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract-es.webp" width="100%" alt="Dos fotos elegidas dentro de Gatos.7z y extraídas sin sacar el resto"><br><b>Saca solo lo que necesitas</b><br>Entra en el comprimido, elige unos archivos y extrae solo esos.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress-es.webp" width="100%" alt="La carpeta Retratos comprimida con otro nombre, en 7z y al nivel máximo"><br><b>Comprime a tu manera</b><br>Elige nombre, formato y nivel: rápido, normal o máximo. Usa todos los núcleos de tu procesador menos uno.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows-es.webp" width="100%" alt="Una pestaña que sale de la ventana, se abre en la suya y vuelve"><br><b>Pestañas entre ventanas</b><br>Sácala y se abre en su propia ventana. Devuélvela cuando quieras.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack-es.webp" width="100%" alt="Tres fotos arrastradas en pila que cambian de pestaña antes de soltarse"><br><b>Arrastra archivos en pila</b><br>Mueve varios a la vez y cambia de pestaña sin soltarlos.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek-es.webp" width="100%" alt="Carpetas de las que asoman sus fotos al pasar el cursor"><br><b>Carpetas que enseñan lo que guardan</b><br>Pasa por encima y sus archivos se asoman, sin abrirla.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look-es.webp" width="100%" alt="La barra espaciadora abre una foto y después un texto en vista rápida"><br><b>Vista rápida</b><br>Pulsa <code>Espacio</code> para ver una foto o leer un texto, y otra vez para cerrar.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy-es.webp" width="100%" alt="Una frase de una nota seleccionada y copiada en la vista rápida, y después una foto que se amplía y se arrastra para recorrerla"><br><b>Copia texto, haz zoom y muévete por las fotos, sin abrir nada</b><br>Pulsa <code>Espacio</code>, selecciona lo que necesites y cópialo. En las fotos, acércate con <code>Ctrl</code> + rueda y arrastra para moverte.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code-es.webp" width="100%" alt="Vista rápida mostrando código Rust con colores y números de línea, una tabla CSV con cabecera fija y cambio a texto plano, un árbol JSON plegable y un aviso de error en un JSON inválido"><br><b>Código, tablas CSV, árboles JSON y audio o vídeo en la vista previa</b><br>Lee código con colores y números de línea, recorre CSV y TSV como tabla, explora JSON en árbol con aviso de errores y reproduce audio o vídeo en la vista rápida.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos-es.webp" width="100%" alt="La vista Fotos con imágenes panorámicas, verticales y cuadradas, bajando por los meses"><br><b>Vista Fotos</b><br>Cada foto entera, sin recortar, con una línea de tiempo para saltar a cualquier mes.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews-es.webp" width="100%" alt="Iconos que crecen y enseñan la portada de un PDF, una hoja de cálculo, una foto, un vídeo y un libro"><br><b>Reconoce cada archivo de un vistazo</b><br>La página, la portada o el fotograma que guarda, o un icono de su tipo. <code>Ctrl</code> + rueda cambia el tamaño.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space-es.webp" width="100%" alt="Liberar espacio encuentra dos copias de la misma foto y elige una"><br><b>Liberar espacio</b><br>Limpia cachés seguras, revisa lo que más pesa y encuentra duplicados. Siempre queda una copia.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw-es.webp" width="100%" alt="Un boceto arrugado en una bola de papel que toca el aro y entra en la papelera"><br><b>Lanzar a la papelera</b><br>Arruga el archivo y encesta. Una gran pamplina.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait-es.webp" width="100%" alt="Una copia se detiene cuando se desconecta Disco USB, espera en el Centro de tareas y la barra de estado, y sigue sola hasta terminar cuando vuelve"><br><b>Copias que esperan</b><br>Si un disco o recurso de red se desconecta a media copia, la operación se detiene sin fallar archivo tras archivo y sigue sola en cuanto vuelve el mismo disco.</td>
  </tr>
</table>

## A tu gusto

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes-es.webp" width="100%" alt="La misma ventana en morado, rosa claro, verde, azul claro, melocotón claro y medianoche"><br><b>Tus colores</b><br>Oscuro, claro o gris, con tu color de acento, tinte de fondo, imagen y opacidad.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views-es.webp" width="100%" alt="Recordar aquí deja una carpeta en fotos y otra en lista"><br><b>Cada carpeta con su vista</b><br>Esta en fotos y aquella en lista. Recuerda la vista y el orden, y puede aplicarlos a las carpetas de dentro.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home-es.webp" width="100%" alt="Una carpeta fijada en Inicio y un bloque oculto que vuelve a mostrarse"><br><b>Un Inicio propio</b><br>Fijados, favoritos, distribuciones, recientes, discos y etiquetas en cada pestaña nueva. Mueve u oculta cada bloque.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu-es.webp" width="100%" alt="Se escribe en el menú contextual para encontrar Añadir al cajón y se fija arriba"><br><b>Un menú con buscador</b><br>Haz clic derecho, escribe para encontrar una acción y fija las que más usas.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar-es.webp" width="100%" alt="El botón Compartir arrastrado a la barra de herramientas"><br><b>Tu barra de herramientas</b><br>Elige sus botones, el orden y cuáles muestran texto.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts-es.webp" width="100%" alt="El atajo para buscar en todo el equipo cambia de Ctrl+P a Ctrl+K"><br><b>Tus atajos</b><br>Cambia las teclas de cada acción desde Configuración.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity-es.webp" width="100%" alt="Una carpeta pintada de rosa, otra con un gato de icono y un archivo con etiqueta"><br><b>Colores, iconos y etiquetas</b><br>Pinta una carpeta, ponle una imagen de icono y etiqueta tus archivos.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar-es.webp" width="100%" alt="Los iconos de la barra lateral pasan de morado a naranja en una rueda de color"><br><b>Barra lateral a tu gusto</b><br>Ordena sus secciones en dos paneles y elige iconos, colores y densidad.</td>
  </tr>
</table>

## Y muchas funciones más

**Moverte y encontrar**

- **Cuatro vistas:** detalles, lista, iconos y columnas, con el tamaño de las carpetas y los archivos ocultos (`Ctrl+H`).
- **Filtros:** por tipo, fecha y tamaño, y puedes guardar los que repites.
- **Buscar en una carpeta:** mientras escribes, con o sin subcarpetas (`Ctrl+Shift+F`).
- **Panel de vista previa:** imagen, texto y datos del archivo elegido (`F11`).
- **Distribuciones guardadas:** abre tu conjunto de paneles y carpetas cuando lo necesites.
- **Sesión:** vuelve a abrirse con las mismas pestañas y paneles. `Ctrl+Alt+W` recupera una pestaña cerrada.
- **Marcadores web:** enlaces en colecciones, junto a tus carpetas.

**Trabajar con archivos**

- **Deshacer y rehacer:** `Ctrl+Z` y `Ctrl+Shift+Z`, con historial (`Ctrl+Alt+Z`).
- **Copias bajo control:** progreso, cancelación y tú decides en cada conflicto: omitir, renombrar, conservar ambos, combinar o reemplazar.
- **Pegar imágenes:** `Ctrl+V` guarda una captura o una imagen copiada como PNG en la carpeta actual.
- **Archivos comprimidos:** explora `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (y `.iso` cuando `bsdtar` esté disponible) como carpetas de solo lectura, abre archivos en su interior, extrae de forma segura con el selector de carpetas integrado y comprime en paralelo a ZIP, tar.gz, tar.xz, tar.zst, 7z y RAR.
- **Papelera:** mira lo que hay dentro y restáuralo.
- **Propiedades:** tamaño en disco, permisos, datos de fotos, vídeos y PDF, y SHA-256.

**Tu equipo y lo que conectas**

- **Discos:** el espacio libre, a la vista. En Linux, móntalos y expúlsalos desde la barra lateral.
- **Red:** abre carpetas de red ya montadas en tu sistema (SMB, NFS, SSHFS, WebDAV) y las conexiones que recuerda Windows. En Windows y Linux también puede conectarse a servidores SMB, WebDAV y SFTP, y buscar servidores SMB cuando se lo pides.
- **Móvil:** envía archivos con KDE Connect y explora dispositivos vinculados, en Linux.
- **Tu sistema:** abre con cualquier aplicación, una terminal en la carpeta (`F4`) y Cajonera como gestor predeterminado, si quieres.
- **Diez idiomas:** español, inglés, francés, alemán, italiano, portugués de Brasil, chino simplificado y tradicional, japonés y coreano.

## Descargar

**Cajonera 0.15.1**

Linux requiere glibc 2.35 o posterior (Ubuntu 22.04 o más reciente). El instalador de Windows es por usuario y no está firmado, así que SmartScreen puede avisar. Se está solicitando la firma gratuita de SignPath Foundation: [Code signing policy](docs/code-signing-policy.md) (en inglés).

| Plataforma | Descarga directa |
| --- | --- |
| Windows x64 | [Instalador (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paquete (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera_0.15.1-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paquete (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera-0.15.1-1.x86_64.rpm) |
| Linux x86_64 | [Instalación por usuario (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-x86_64.zip) |

Las versiones ZIP portátiles de Windows se extraen en una carpeta con permisos de escritura. Mantén `portable.txt` junto al ejecutable para guardar configuración, estado y caché en `data/`; al quitarlo se vuelve a `%APPDATA%` y `%LOCALAPPDATA%` sin migrar datos. Para actualizar, descarga otro ZIP y conserva `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.1/SHA256SUMS) · [Notas de la versión](docs/release-notes-0.15.1.md)

Todavía falta probarlo en un escritorio KDE Plasma real y en más equipos Windows: cualquier informe ayuda.

## Instalación

En Windows, abre el instalador. En Linux, ejecuta la orden de tu distribución junto al paquete descargado (el `.rpm` no va firmado):

```sh
sudo apt install ./cajonera_0.15.1-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.1-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.1-1.x86_64.rpm      # openSUSE
```

En NixOS, o en otro Linux con flakes de Nix activados:

```sh
nix run github:javicordero/cajonera
```

Consulta [Instalar Cajonera](docs/install.md#nix-flake) para `nix build`, `nix develop` y el módulo de NixOS. Cajonera no está en nixpkgs.

<details>
<summary><b>macOS (experimental)</b></summary>

El soporte de macOS es experimental para Apple Silicon (`aarch64`) e Intel (`x86_64`). Usa renderizado Metal y atajos nativos con `⌘`. La vista integrada de Papelera lee `~/.Trash` y ofrece un acceso directo a Ajustes de Privacidad para Acceso total al disco, además de un respaldo en Finder. Cajonera puede revelar elementos en Finder, abrir Terminal y explorar volúmenes externos.

Descarga el ZIP de tu Mac en la [tabla de descargas](#descargar), ábrelo y mueve `Cajonera.app` a `~/Applications`. Apple no ha verificado la app, así que macOS la bloquea la primera vez: tras intentar abrirla, ve a **Ajustes del Sistema → Privacidad y seguridad** y pulsa **Abrir igualmente**.

También puedes compilarla desde el código fuente y empaquetar el ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Instala para el usuario actual en `~/Applications`. El instalador pregunta de forma interactiva, con `[y/N]` (No) por defecto, antes de cambiar el explorador predeterminado; crea una copia de seguridad automática y puede restaurar Finder limpiamente:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.1-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

El bundle solo tiene una firma provisional ad-hoc: todavía no tiene firma Developer ID ni notarización. La app no se actualiza sola: descarga el ZIP nuevo de cada versión.

</details>

<details>
<summary><b>Compilar desde el código</b></summary>

Necesitas [rustup](https://rustup.rs/) (el repositorio fija Rust **1.100.1**), Git y, en Linux, `libxkbcommon`, `wayland` y un controlador Vulkan que funcione. Con `ffprobe` y `pdfinfo` en el PATH, Propiedades muestra más detalles de multimedia y PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, instala en ~/.local
```

En Windows x64 el ejecutable queda en `target\release\cajonera.exe`. Para generar los paquetes, consulta [Empaquetado](packaging/README.md).

</details>

<details>
<summary><b>Instalar con IA</b></summary>

Para instalar desde el código en Linux, copia este bloque en un agente con acceso a la terminal.

```text
Instala Cajonera para mi usuario de Linux desde el repositorio público
https://github.com/javicordero/cajonera (v0.15.1).
Comprueba los requisitos de docs/install.md: rustup selecciona Rust 1.100.1
desde rust-toolchain.toml, y Linux necesita libxkbcommon, wayland y un
controlador Vulkan que funcione. Usa una copia limpia y no uses sudo.
Desde la raíz del repositorio, detente si falla algún paso:
cargo build --release --locked -p cajonera
./packaging/install.sh
Comprueba el ejecutable y la entrada de escritorio:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Dime cómo abrirlo o qué falta.
```

</details>

## Atajos

| Acción | Teclas |
| --- | --- |
| Nueva pestaña / cerrar pestaña | `Ctrl+T` / `Ctrl+W` |
| Mover pestaña a la izquierda / derecha | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nueva ventana | `Ctrl+N` |
| Dividir a la derecha / abajo | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticales, 2 horizontales, 3 o 4 paneles | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Ir al panel 1–4 / cerrar panel | `Alt+1…4` / `Alt+Shift+W` |
| Buscar en todo el PC | `Ctrl+P` |
| Buscar y ejecutar cualquier acción | `Ctrl+J` |
| Editar la ruta / buscar | `Ctrl+L` / `Ctrl+F` |
| Buscar en subcarpetas | `Ctrl+Shift+F` |
| Archivos ocultos | `Ctrl+H` |
| Vista rápida | `Espacio` |
| Deshacer / rehacer | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Vista previa / propiedades | `F11` / `Alt+Enter` |
| Terminal aquí / configuración | `F4` / `Ctrl+,` |

[Todos los atajos](docs/shortcuts.md).

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: un ordenador antiguo escribe 4 8 15 16 23 42 en su pantalla"></a></p>

Cajonera es el proyecto **#004** de **My PC, My Software**.

Los otros proyectos:

- **#001** [Capturador](https://github.com/javicordero/capturador): Capturas de pantalla en lote.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminal que te sugiere comandos mientras escribes.
- **#003** [Marco](https://github.com/javicordero/marco): Visor de imágenes que permite copiar el texto de una foto.

Os cuento:

Llevaba un tiempo con ganas de desarrollar algo, pero no se me ocurría nada… Entonces se me ocurrió: ¿por qué no todo?

Instalé un Arch Linux vacío y empecé a desarrollar cada aplicación que necesitaba.

[Descubre My PC, My Software →](https://mypcmysoftware.com/)

## Documentación y privacidad

Cajonera no tiene cuentas ni telemetría. La configuración, la sesión y las miniaturas se guardan en tu equipo, y los archivos borrados van a la Papelera del sistema. `Ctrl+P` guarda en local un índice con los nombres de archivos y carpetas, nunca con su contenido. También recuerda ahí lo que más abres, para mostrarlo antes; puedes desactivarlo o borrarlo en Ajustes.

[Instalación](docs/install.md) · [Compilación](docs/build.md) · [Funciones](docs/features.md) · [Arquitectura](docs/architecture.md) · [Diseño](docs/design.md) · [Rendimiento](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [Licencia MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
