<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Cada carpeta en su cajón.</strong></p>

<p align="center">Gestor de archivos nativo para Linux, Windows y macOS · Pre-alfa · Proyecto #004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alfa" src="https://img.shields.io/badge/Pre--alfa-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>¿Te gusta Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Apoya su desarrollo en Ko-fi" src="https://img.shields.io/badge/Apoya%20su%20desarrollo%20en%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Español</b> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#funciones-destacadas">Funciones</a> ·
  <a href="#personalización">Personalización</a> ·
  <a href="#my-pc-my-software">El proyecto</a> ·
  <a href="#descargar-cajonera-073">Descargar</a> ·
  <a href="#rendimiento">Rendimiento</a> ·
  <a href="#instalar-con-ia">Instalar con IA</a> ·
  <a href="#instalación-manual">Instalación manual</a> ·
  <a href="#atajos">Atajos</a>
</p>

**Estado:** v0.8.0 añade barras de pestañas por panel, acoplamiento en paneles divididos con guías, arrastre de pestañas entre ventanas (`Ctrl+N`) y una corrección en listados de red. [Abre una incidencia](https://github.com/javicordero/cajonera/issues/new) o escríbeme en [X](https://x.com/javicordero_dev).

[![Cajonera en acción: carpetas que se asoman, un arrastre en cascada, cuatro paneles y una bola de papel a la papelera](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004-es.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004-es.mp4)

[Descargar el vídeo con sonido](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004-es.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## Funciones destacadas

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade-es.webp" width="560" alt="Arrastrando una foto por cuatro niveles de carpetas en cascada y soltándola dentro de la última, ya abierta, en un solo gesto"><br><b>Mueve archivos entre carpetas y sus subcarpetas</b><br>Mantén un archivo sobre una carpeta y sus subcarpetas se abren en cascada. Sueltas donde quieras en un solo gesto.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer-es.webp" width="560" alt="Reuniendo en el cajón carteles, documentos y multimedia de tres carpetas, quitando uno y moviendo el resto a una cuarta"><br><b>El cajón</b><br>Reúne archivos de varias carpetas y cópialos o muévelos todos juntos a otra.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek-es.webp" alt="Carpetas que asoman sus fotos al pasar el cursor por encima"><br><b>Carpetas que enseñan lo que guardan</b><br>Pasa por encima y asoman sus archivos.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack-es.webp" alt="Tres fotos seleccionadas con un recuadro y arrastradas en pila a una carpeta"><br><b>Arrastra archivos en pila</b><br>Selecciona varios y muévelos todos a la vez.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes-es.webp" alt="Dividiendo la ventana hasta cuatro paneles y arrastrando fotos de uno a otro"><br><b>Paneles múltiples</b><br>Uno, dos en columnas, dos en filas, tres o cuatro. Arrastra archivos de uno a otro y guarda tus disposiciones.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos-es.webp" alt="Una carpeta que pasa a la vista Fotos, recorre tres años y salta de vuelta a un mes"><br><b>Vista Fotos</b><br>Tus imágenes sin recortar, con una línea de tiempo para saltar a cualquier mes o año.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space-es.webp" alt="Limpiando cachés seguras y eligiendo después una descarga grande en Archivos pesados"><br><b>Liberar espacio</b><br>Limpia cachés seguras y revisa lo que más pesa antes de borrar nada.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw-es.webp" alt="Un documento arrugado en una bola de papel y encestado en una papelera"><br><b>Lanzar a la papelera</b><br>Arruga el archivo y encéstalo, gran pamplina.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews-es.webp" width="400" alt="Una carpeta de Descargas cuyos iconos crecen y enseñan la página, la portada o el fotograma de cada archivo"><br><b>Reconoce cada archivo de un vistazo</b><br>Ves la página, la portada o el fotograma que guarda, o un icono de su tipo.</td>
  </tr>
</table>

- **Inicio**: una pestaña nueva abre lo que hayas fijado, tus favoritos, distribuciones, recientes y discos, con un campo para ir a cualquier carpeta.
- **Búsqueda por categorías**: sin índice, con miniaturas y teclado; busca en la carpeta o en sus subcarpetas.
- **Un menú contextual con buscador**: haz clic derecho y escribe para encontrar una acción, y fija arriba las que más uses.
- **Marcadores web**: guarda enlaces en colecciones junto a tus carpetas.
- **Dispositivos conectados**: envía archivos con KDE Connect y explora dispositivos SFTP vinculados cuando estén disponibles.
- **Ubicaciones de red**: abre desde la barra lateral montajes de red existentes y conexiones recordadas de Windows; Cajonera no busca servidores ni crea conexiones.
- **Vistas**: detalles, lista, iconos y columnas, agrupar por tipo, tamaños de carpeta, pestañas y vista previa (`F11`). Cada carpeta puede recordar su vista y su orden, y aplicarlos a las carpetas de dentro (`Ctrl+Shift+S`).
- **Más información y ajustes**: consulta los formatos en Propiedades, completa rutas desde las migas de pan y personaliza iconos y colores de carpetas.
- **Barra de herramientas a tu medida**: haz clic derecho en ella para elegir sus acciones, su orden y cuáles muestran texto.
- **Operaciones seguras**: conflictos, progreso, cancelación y Papelera con restauración.
- **A tu escritorio**: tema oscuro, claro o del sistema, en español, inglés, francés, alemán, italiano, portugués de Brasil, chino simplificado y tradicional, japonés y coreano.

## Personalización

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors-es.webp" alt="Cambiando Cajonera de oscuro a claro y a gris oscuro en Configuración, eligiendo el color de acento y el tinte de fondo en ruedas de color, poniendo una imagen de fondo y bajando la opacidad de la ventana"><br><b>Personalízala a tu gusto</b><br>Elige tema claro, oscuro o gris oscuro, el color de acento y el tinte de fondo, pon una imagen de fondo y ajusta la opacidad de la ventana, todo con vista previa en vivo.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar-es.webp" alt="Personalizando la barra lateral en su ventana de propiedades: mostrando Etiquetas, arrastrando Dispositivos al panel inferior, eligiendo iconos y colores en ruedas de color y activando los divisores de sección"><br><b>Barra lateral a tu gusto</b><br>Coloca las secciones en el panel superior o inferior, elige sus iconos y colores, muestra etiquetas y recientes y ajusta la densidad.</td>
  </tr>
</table>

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

## Descargar Cajonera 0.8.0

Linux requiere glibc 2.35 o posterior (Ubuntu 22.04 o más reciente). El instalador de Windows es por usuario y no está firmado, así que SmartScreen puede avisar.

| Plataforma | Descarga directa |
| --- | --- |
| Windows x64 | [Instalador (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Paquete (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Paquete (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [Instalación por usuario (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

Las versiones ZIP portátiles de Windows se extraen en una carpeta con permisos de escritura. Mantén `portable.txt` junto al ejecutable para guardar configuración, estado y caché en `data/`; al quitarlo se vuelve a `%APPDATA%` y `%LOCALAPPDATA%` sin migrar datos. Para actualizar, descarga otro ZIP y conserva `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [Notas de la versión](docs/release-notes-0.8.0.md)

Todavía falta probarlo en un escritorio KDE Plasma real y en más equipos Windows: cualquier informe ayuda.

## Soporte experimental para macOS

El soporte de macOS es experimental para Apple Silicon (`aarch64`) e Intel (`x86_64`). Usa renderizado Metal y atajos nativos con `⌘`. La vista integrada de Papelera lee `~/.Trash` y ofrece un acceso directo a Ajustes de Privacidad para Acceso total al disco, además de un respaldo en Finder. Cajonera puede revelar elementos en Finder, abrir Terminal y explorar volúmenes externos.

Descarga el ZIP de tu Mac en la [tabla de descargas](#descargar-cajonera-073), ábrelo y mueve `Cajonera.app` a `~/Applications`. Apple no ha verificado la app, así que macOS la bloquea la primera vez: tras intentar abrirla, ve a **Ajustes del Sistema → Privacidad y seguridad** y pulsa **Abrir igualmente**.

También puedes compilarla desde el código fuente y empaquetar el ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Instala para el usuario actual en `~/Applications`. El instalador pregunta de forma interactiva, con `[y/N]` (No) por defecto, antes de cambiar el explorador predeterminado; crea una copia de seguridad automática y puede restaurar Finder limpiamente:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.8.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

El bundle solo tiene una firma provisional ad-hoc: todavía no tiene firma Developer ID ni notarización. La app no se actualiza sola: descarga el ZIP nuevo de cada versión.

## Rendimiento

Cajonera está escrita en Rust sobre [Rune](https://github.com/anomalyco/rune), sin navegador embebido. Las carpetas grandes se listan en streaming y las vistas solo dibujan lo visible.

**Windows 11 · sobremesa · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Medida | Resultado |
| :--- | ---: |
| Primer fotograma (mediana, 6 arranques) | **0,23 s** |
| Memoria en reposo | **115 MiB** |
| Memoria con 10.000 elementos | **121 MiB** |
| CPU en reposo | **0,1 %** de un núcleo |

Son escenas de demostración, no carpetas reales, y el equipo es potente: en el portátil de referencia (HP Pavilion 15) aún no está medido. [Método y detalle](docs/performance.md).

## Instalar con IA

Para instalar desde el código en Linux, copia este bloque en un agente con acceso a la terminal.

```text
Instala Cajonera para mi usuario de Linux desde el repositorio público
https://github.com/javicordero/cajonera (v0.8.0).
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

## Instalación manual

Con los paquetes de Linux ya [descargados](#descargar-cajonera-073), ejecuta la orden de tu distribución. El `.rpm` no va firmado:

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

Para compilarlo tú:

Necesitas [rustup](https://rustup.rs/) (el repositorio fija Rust **1.100.1**), Git y, en Linux, `libxkbcommon`, `wayland` y un controlador Vulkan que funcione. Con `ffprobe` y `pdfinfo` en el PATH, Propiedades muestra más detalles de multimedia y PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, instala en ~/.local
```

En Windows x64 el ejecutable queda en `target\release\cajonera.exe`. Para generar los paquetes, consulta [Empaquetado](packaging/README.md).

## Atajos

| Acción | Teclas |
| --- | --- |
| Nueva pestaña / cerrar pestaña | `Ctrl+T` / `Ctrl+W` |
| Mover pestaña a la izquierda / derecha | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nueva ventana | `Ctrl+N` |
| Dividir a la derecha / abajo | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticales, 2 horizontales, 3 o 4 paneles | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Ir al panel 1–4 / cerrar panel | `Alt+1…4` / `Alt+Shift+W` |
| Editar la ruta / buscar | `Ctrl+L` / `Ctrl+F` |
| Buscar en subcarpetas | `Ctrl+Shift+F` |
| Archivos ocultos | `Ctrl+H` |
| Vista previa / propiedades | `F11` / `Alt+Enter` |
| Terminal aquí / configuración | `F4` / `Ctrl+,` |

[Todos los atajos](docs/shortcuts.md).

## Documentación y privacidad

Cajonera no tiene cuentas ni telemetría. La configuración, la sesión y las miniaturas se guardan en tu equipo, los archivos borrados van a la Papelera del sistema y la búsqueda no mantiene un índice.

[Instalación](docs/install.md) · [Compilación](docs/build.md) · [Funciones](docs/features.md) · [Arquitectura](docs/architecture.md) · [Diseño](docs/design.md) · [Rendimiento](docs/performance.md) · [Licencia MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
