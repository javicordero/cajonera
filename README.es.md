<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Cada carpeta en su cajón.</strong></p>

<p align="center">Gestor de archivos nativo para Linux y Windows · Pre-alfa · Proyecto #003 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.2.0"><img alt="Linux · 0.2.0" src="https://img.shields.io/badge/Linux-0.2.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.2.0"><img alt="Windows x64 · 0.2.0" src="https://img.shields.io/badge/Windows_x64-0.2.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.2.0.md"><img alt="Pre-alfa" src="https://img.shields.io/badge/Pre--alfa-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Español</b></p>

<p align="center">
  <a href="#descargar-cajonera-020">Descargar</a> · <a href="#my-pc-my-software">El proyecto</a> · <a href="#instalar-con-ia">Instalar con IA</a> · <a href="#instalación-manual">Instalación manual</a> · <a href="#funciones-destacadas">Funciones destacadas</a> · <a href="#atajos">Atajos</a> · <a href="#rendimiento">Rendimiento</a> · <a href="#documentación">Documentación</a>
</p>

**Estado:** v0.2.0 es la última release, todavía pre-alfa mientras v1 sigue en desarrollo. Linux es el objetivo principal, con Arch Linux, KDE Plasma y Wayland como escritorio de referencia; los paquetes de Windows x64 son experimentales hasta validarse en una máquina Windows física. Consulta las [notas de la versión](docs/release-notes-0.2.0.md) o compila desde el código fuente.

**Pruébalo desde una copia:** compila con `cargo build --release -p cajonera`, ejecuta `./target/release/cajonera` y pulsa `Ctrl+T` para abrir una segunda pestaña. `F11` abre el panel de vista previa del archivo seleccionado.

## Descargar Cajonera 0.2.0

Segunda release, todavía pre-alfa (0.2.0, no 1.0), compilada a mano mientras la facturación de GitHub Actions está bloqueada: los artefactos Linux se compilaron en Arch Linux y necesitan glibc 2.44 o posterior; la plataforma objetivo sigue siendo Arch Linux + KDE Plasma 6 + Wayland, cuya validación en la máquina real está aún pendiente. En Windows esta vez se publica un .exe portable (no el instalador Inno): sin firmar, SmartScreen puede avisar, y la validación nativa en Windows sigue pendiente.

| Plataforma | Descarga directa |
| --- | --- |
| Windows x64 | [Portátil (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x64.exe) |
| Debian / Ubuntu amd64 | [Paquete (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/cajonera_0.2.0-1_amd64.deb) |
| Linux x86_64 | [Instalación por usuario (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.2.0/SHA256SUMS) · [Notas de la versión](docs/release-notes-0.2.0.md)

El tarball por usuario de Linux es una instalación gestionada y puede buscar actualizaciones firmadas en releases estables firmadas; esta 0.2.0 manual no incluye manifiestos firmados, así que aún no aparecerá aviso de actualización en la app. El .deb se actualiza con el gestor de paquetes y el AppImage descargando el archivo nuevo; tu configuración se conserva en ambos casos.

## My PC, My Software

Instalé Arch Linux y KDE Plasma en un viejo HP Pavilion y paré justo antes de descargar los programas de siempre. ¿Y si me hacía mis propias herramientas con Rust y [Rune](https://github.com/anomalyco/rune)?

Cajonera es el proyecto **#003**. El nombre viene del mueble: muchos cajones organizados como una sola pieza.

![My PC, My Software: el portátil del proyecto y las siete fichas de proyecto, con #003 Cajonera resaltada en lavanda](docs/assets/desktop-es.png)

### ¿Cómo ordenaría una semana de descargas?

| Proyecto | Un paso |
| :--- | :--- |
| `#001` Capturador | Capturo las imágenes. |
| `#003` **[Cajonera](#funciones-destacadas)** | **Las muevo a carpetas y envío el resto a la Papelera.** |
| `#005` Papelillo | Escribo las notas en Markdown. |
| `#004` Chivato | Miro qué procesos consumen CPU. |
| `#002` Cacharrito | Lanzo la limpieza en la terminal. |
| `#000` My PC, My Software | Publico la entrada en español e inglés. |

## Instalar con IA

**Linux:** copia este bloque en un agente con acceso a la terminal. El repositorio es privado, así que el agente necesita acceso. La compilación está verificada en Arch Linux bajo WSL2; la instalación real en KDE Plasma sigue pendiente.

```text
Instala Cajonera para mi usuario de Linux desde el repositorio privado
github.com/javicordero/cajonera (main). Necesitas acceso al repositorio.
Comprueba los requisitos de docs/install.md: rustup selecciona Rust 1.100.1
desde rust-toolchain.toml, y Linux necesita libxkbcommon, wayland y un
controlador Vulkan que funcione. Usa una copia limpia y no sobrescribas mi trabajo.
Desde la raíz del repositorio:
cargo build --release -p cajonera
./packaging/install.sh
Comprueba el ejecutable y la entrada de escritorio:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Dime cómo abrirlo o qué falta.
```

## Instalación manual

Requisitos: [rustup](https://rustup.rs/) (el repositorio fija Rust **1.100.1** en `rust-toolchain.toml`), Git para descargar Rune en su revisión fijada y, en Linux, `libxkbcommon`, `wayland` y un controlador Vulkan que funcione. La compilación para Windows x64 es experimental y queda pendiente la validación nativa. Con `ffprobe` (FFmpeg) y `pdfinfo` (Poppler) en el PATH, [Propiedades](docs/features.md#416-properties) muestra detalles adicionales de multimedia y PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release -p cajonera
./packaging/install.sh
~/.local/bin/cajonera
```

El instalador escribe en `~/.local` por defecto (`PREFIX` lo cambia) e instala el binario, la entrada de escritorio y los iconos de hicolor. El lanzador usa la ruta absoluta. Para abrir las carpetas locales con Cajonera, responde `y` cuando lo pregunte el instalador. También puedes elegirla después en KDE Plasma desde **Preferencias del sistema → Aplicaciones → Aplicaciones predeterminadas → Gestor de archivos**.

<details>
<summary>Generar los paquetes de release en local</summary>

En Linux, después de `cargo build --release --locked -p cajonera`:

```sh
bash packaging/linux/build-tarball.sh --skip-build
bash packaging/linux/build-deb.sh --skip-build
bash packaging/linux/build-appimage.sh --skip-build
```

En Windows x64, con Inno Setup 6:

```powershell
.\packaging\build-installer.ps1 -SkipBuild
```

La salida queda en `packaging/linux/out/` y `packaging/out/`. Los workflows compilan ambas plataformas para futuras etiquetas, pero aún no hay releases públicas. Consulta [Empaquetado](packaging/README.md).

</details>

<details>
<summary>Ejecutar el ciclo de desarrollo de Rune</summary>

Desde `crates/cajonera`, donde vive `rune.toml`:

```sh
rune dev
```

En Windows reinicia al detectar cambios; en Linux puede parchear en caliente si está instalada la CLI de Dioxus 0.7.10. `rune check` verifica las revisiones de Rune.

</details>

<details>
<summary>Paquete de Arch (solo local)</summary>

`packaging/arch/PKGBUILD` se compila en local, pero todavía no es publicable: la URL de origen es un marcador, la suma es `SKIP` y la licencia es `custom` sin archivo LICENSE. No hay nada publicado. Consulta [Empaquetado](packaging/README.md).

</details>

## Funciones destacadas

- **Pestañas y dos paneles.** Pestañas, historial por panel y vista dividida (`F3`) con orientación intercambiable (`Shift+F3`).
- **Las carpetas grandes no se atascan.** El listado llega en streaming, los metadatos se completan en una segunda pasada y las vistas de detalles, lista e iconos están virtualizadas.
- **Mueve archivos sin perderlos.** Copiar, mover, renombrar, duplicar, enviar a la Papelera y borrar definitivamente, con diálogo de conflictos, progreso, cancelación y diario de operaciones. Arrastra un archivo sobre una carpeta y mantenlo ahí: las subcarpetas se despliegan en cascada para soltar varios niveles dentro en un solo arrastre.
- **Vacía la Papelera a propósito.** Consulta la Papelera del sistema, restaura elementos y solo la vacía tras confirmar.
- **Busca sin índice.** Filtra la carpeta actual mientras escribes o busca en subcarpetas a demanda, con resultados en streaming y un botón de parada.
- **Se adapta a tu escritorio.** Tema Oscuro, Claro o Sistema, inglés y español, e integración con Linux para tipos MIME, volúmenes montados y la terminal.

## Atajos

Valores por defecto en Linux y Windows (`mod` = `Ctrl`). Solo aparecen los atajos cableados hoy en la aplicación.

| Acción | Teclas |
| --- | --- |
| Nueva pestaña / cerrar pestaña | `Ctrl+T` / `Ctrl+W` |
| Pestaña siguiente / anterior | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Editar la ruta | `Ctrl+L` |
| Buscar en la carpeta | `Ctrl+F` |
| Buscar en subcarpetas | `Ctrl+Shift+F` |
| Mostrar u ocultar archivos ocultos | `Ctrl+H` |
| Atrás / adelante / subir | `Alt+Left` / `Alt+Right` / `Alt+Up` |
| Abrir la terminal aquí | `F4` |
| Recargar | `F5` o `Ctrl+R` |
| Vista dividida / orientación | `F3` / `Shift+F3` |
| Propiedades | `Alt+Enter` |
| Panel de vista previa | `F11` |
| Configuración | `Ctrl+,` |

Los atajos personalizados de `config.toml` (`[keymap.override]`) se leen y se conservan, pero todavía no hay un resolutor que los aplique.

## Rendimiento

Todavía no hay mediciones en el portátil de referencia (HP Pavilion 15). El método reproducible está en [scripts/measure.sh](scripts/measure.sh); la base de [docs/performance.md](docs/performance.md) se midió en el equipo de desarrollo Windows, no en el objetivo.

## Documentación

- [Instalación](docs/install.md) · [Compilación](docs/build.md) · [Empaquetado](packaging/README.md)
- [Funciones](docs/features.md) · [Atajos](docs/shortcuts.md)
- [Arquitectura](docs/architecture.md) · [Diseño](docs/design.md) · [i18n](docs/i18n.md)
- [Capa de plataforma Linux](docs/platform-linux.md) · [Base de rendimiento](docs/performance.md)
- Investigación: [Rune](docs/research/rune.md) · [Crates de Rust](docs/research/rust-crates.md) · [Gestores de archivos](docs/research/file-managers.md)

## Datos y privacidad

Cajonera guarda la configuración, la sesión y las miniaturas en caché en tu equipo, en los directorios XDG (`~/.config/cajonera/`, `~/.local/state/cajonera/` y `~/.cache/cajonera/`). Los archivos borrados van a la Papelera del sistema. La búsqueda no mantiene un índice persistente.

## Licencia

La licencia aún no está decidida; no hay archivo `LICENSE`. El paquete de Arch usa `license=('custom')` hasta que cambie.

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a></p>