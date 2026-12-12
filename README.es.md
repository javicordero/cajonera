# Cajonera

Un gestor de archivos nativo escrito en Rust con el framework de interfaz [Rune](https://github.com/anomalyco/rune).

## Qué es Cajonera

Cajonera es un gestor de archivos de escritorio: recorre carpetas, abre archivos y los copia, mueve, renombra, envía a la papelera o borra, con pestañas, paneles divididos, búsqueda, vista previa y una vista de Papelera. Rune dibuja la interfaz; el trabajo de sistema de archivos corre en workers nativos de Rust, nunca en el hilo de la interfaz.

El nombre viene del mueble: muchos cajones organizados como una sola pieza.

## Parte de «nothing installed. time to build.»

Cajonera es el proyecto **#003** de **«nothing installed. time to build.»**, un proyecto de Javier Cordero.

## Estado

**v1 en desarrollo, sin versiones publicadas.** Hoy Cajonera se compila y ejecuta desde el código fuente.

**Funciona hoy:**
- Navegación con listado en streaming y una segunda pasada de metadatos.
- Pestañas, dibujo de la división en dos paneles e historial atrás/adelante/sube por panel (la división se abre desde el menú desbordado de la barra; F3 no está asignado).
- Vistas de detalles, lista e iconos con selección por teclado y ratón.
- Migas de pan, barra de ruta editable con validación en línea y vigilancia de la carpeta en vivo.
- Búsqueda recursiva a demanda con panel de resultados.
- Operaciones de archivos desde el menú contextual y atajos: copiar, cortar, pegar, renombrar, papelera, borrado definitivo y crear carpeta/archivo, con diálogo de conflictos.
- Miniaturas de imágenes en las vistas de archivos, dibujadas desde una caché acotada.
- Restauración de sesión, aviso de recuperación del journal al arrancar y catálogos en inglés y español.
- Integración de escritorio Linux en la librería core (MIME, entradas .desktop, montajes/udisks2, detección de terminal).

**En curso:** el diálogo de Ajustes, la vista de Papelera, el panel de vista previa, arrastrar y soltar, el resto de la interfaz de operaciones (duplicar, deshacer/rehacer, restaurar desde la Papelera) y el empaquetado/release (el paquete Arch se construye en local pero aún no se publica nada).

## Funciones (alcance de v1)

Este es el objetivo completo de v1, no una promesa de que todo esté ya en la interfaz:

- **Navegación:** barra lateral con lugares, dispositivos y favoritos, migas de pan y barra de ruta editable, historial atrás/adelante/sube por panel.
- **Vistas:** detalles, lista e iconos, virtualizadas para carpetas grandes.
- **Pestañas y paneles divididos:** pestañas reordenables y división en dos paneles por pestaña.
- **Operaciones de archivos:** copiar, mover, duplicar, renombrar, papelera y borrado definitivo, con resolución de conflictos, progreso, cancelación y reintento.
- **Papelera:** ver, restaurar y vaciar la Papelera.
- **Búsqueda:** filtra la carpeta actual o busca en subcarpetas a demanda, sin índice persistente.
- **Vista previa:** inspector opcional con metadatos, imágenes y texto limitado.
- **Temas:** oscuro por defecto, claro disponible.
- **Idiomas:** inglés y español.

La especificación completa de comportamiento está en [docs/features.md](docs/features.md) (en inglés); su tabla de estado indica qué está implementado, parcial o pendiente.

## Plataformas

- **Linux (objetivo principal):** Arch Linux, KDE Plasma, Wayland.
- **Windows (más adelante):** el código mantiene una frontera de plataforma para Windows y Windows es el host de desarrollo actual, pero v1 apunta primero a Linux.

## Compilar y ejecutar

Requiere Rust **1.100.1** (fijado en `rust-toolchain.toml`) y, en Linux, las bibliotecas libxkbcommon y cliente de Wayland.

```sh
cargo build --release -p cajonera
./target/release/cajonera
```

Para el ciclo de desarrollo de Rune usa `rune dev` (reinicio al detectar cambios en Windows; parche en caliente en Linux cuando la CLI de Dioxus está disponible). Consulta [docs/build.md](docs/build.md) para requisitos, tests y solución de problemas, y [docs/install.md](docs/install.md) para la instalación.

## Documentación

- [Instalación](docs/install.md) · [Compilación](docs/build.md)
- [Funciones](docs/features.md) · [Atajos](docs/shortcuts.md)
- [Arquitectura](docs/architecture.md) · [Diseño](docs/design.md) · [i18n](docs/i18n.md)
- Investigación: [Rune](docs/research/rune.md) · [Crates de Rust](docs/research/rust-crates.md) · [Gestores de archivos](docs/research/file-managers.md)

## Capturas de pantalla

**Pendientes.** Aún no hay capturas: la interfaz de v1 se está construyendo. TODO: añadir capturas reales cuando la interfaz esté lista.

## Licencia

**TODO:** la licencia aún no se ha decidido.

---

[English](README.md)
