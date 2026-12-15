# AGENTS.md — Cajonera

Reglas de trabajo del repositorio. El producto, la especificación y el estado
viven en `docs/features.md`, `docs/architecture.md`, `docs/design.md` y
`docs/shortcuts.md`.

## Guías compartidas

Consulta `../rune-desktop-guidelines/README.md` y
`../rune-desktop-guidelines/AGENTS.md`. Aplica
`../rune-desktop-guidelines/PROMPT.md` según el alcance de la tarea.

Cajonera es el proyecto **#003**, con identificador web `file-manager` y ficha
en `../rune-desktop-guidelines/paletas/cajonera.md`. El repositorio es privado.
Mantén la ficha al día al cambiar la identidad visual o los datos del
repositorio, y no edites las fichas de otras aplicaciones.

## Arquitectura real

- Workspace Cargo con dos crates: `crates/cajonera-core` (servicios y
  contratos del núcleo: `fs`, `fsops`, `nav`, `search`, `thumb`, `watch`,
  `config`, sesión y plataforma Linux; sin Rune, GPU ni ventana) y
  `crates/cajonera` (aplicación Rune, vistas y binario `cajonera`).
- Rust **1.100.1** fijado en `rust-toolchain.toml`; edición 2024,
  `rust-version = "1.100"` y resolver 3. La versión del workspace es 0.1.0 y
  v1 sigue en desarrollo, sin releases.
- Rune se fija con una sola revisión,
  `45c195d24a0bd86f388a9f17d3a4446b45262c8f`, en
  `[workspace.dependencies]` y en cada entrada de `[patch.crates-io]` de
  `Cargo.toml`. No mezcles URLs ni revisiones.
- Objetivo principal: Arch Linux + KDE Plasma + Wayland. Windows solo es una
  frontera de plataforma en el código y el host de desarrollo actual; v1 no
  diseña para Windows.
- No hay CI (no existe `.github/`): no afirmes comprobaciones en CI. Las
  puertas se ejecutan a mano.

## Comandos y puertas

- Compilar: `cargo build --release -p cajonera`; ejecutar
  `./target/release/cajonera`.
- Desarrollo Rune desde `crates/cajonera`: `rune dev`.
- Pruebas: `cargo test --workspace`.
- Calidad: `cargo fmt --check`,
  `cargo check --workspace --all-targets` y
  `cargo clippy --workspace --all-targets`.
- Requisitos Linux: `libxkbcommon`, `wayland` y un driver Vulkan funcional
  (`docs/install.md`, `packaging/arch/PKGBUILD`).
- Instalación local: `./packaging/install.sh` (`PREFIX=` y
  `CAJONERA_BINARY=`); paquete Arch: `makepkg --nodeps`, solo local.

## Rendimiento para la web

- Sigue `../rune-desktop-guidelines/rendimiento/README.md`. Registra cada serie
  en `../rune-desktop-guidelines/rendimiento/file-manager/<serie>.json`, con
  el identificador de la ficha.
- Conserva aquí el método y las pruebas: `scripts/measure.sh` y
  `docs/performance.md`. `scripts/measure.sh --check` valida el entorno;
  `--scenes all --reps 20 --no-window` mide las escenas sin ventana.
- Usa `"machine": "pavilion-15-v1"` solo si mediste en el portátil de
  referencia. Las cifras actuales de `docs/performance.md` son de un equipo de
  desarrollo Windows (Ryzen 7 7800X3D, RTX 4080 SUPER): no las atribuyas al
  Pavilion ni las copies al catálogo como si lo fueran.
- Registra muestras reales, revisión, fecha, unidad, condiciones y etiquetas
  en español e inglés. No inventes números.

## Iconos y cabecera del README

- El icono oficial es `../rune-desktop-guidelines/iconos/file-manager/icon.png`.
  El SVG y los PNG de `assets/icons/` son el icono de producto del repo y no
  son ese glifo.
- Para la cabecera, copia el PNG oficial byte a byte a `docs/assets/`, anota
  procedencia y SHA-256, y no lo recolorees, redimensiones ni alteres. No
  sustituyas con él el icono de ventana, los lanzadores ni el empaquetado sin
  una tarea explícita.
- El glifo no alcanza 3:1 sobre blanco. La cabecera usa una placa neutra
  `#141724` solo en tema claro (`<picture>` con `prefers-color-scheme`); no
  añadas la placa en ambos temas.

## Documentación

- Los documentos técnicos de `docs/` están en inglés. El README público existe
  en inglés (`README.md`) y español (`README.es.md`): mantén ambos con los
  mismos comandos, alcance, límites y enlaces, y revisa las anclas.
- No hay capturas ni mapas `desktop-en.png`/`desktop-es.png` versionados. No los
  generes sin acordarlo; si se añaden, actualiza ambos README.

## Commits

- Un commit por cambio lógico, con prefijo cuando aclare el área
  (`docs:`, `feat(ui):`, `refactor(app):`). El historial mezcla mensajes en
  inglés y español; escribe un mensaje claro y concreto.
- Antes de commitear: `git status --short --branch`, `git diff --check` y las
  puertas de arriba.
- Añade archivos por ruta; no uses `git add -A` ni incluyas cambios de otros
  agentes. Mantén los commits de documentación separados de los de código.

## Aprendizajes compartidos

Cuando una experiencia mejore el método, documenta el problema, la decisión,
cómo se verificó y sus límites. Si la API depende de Rune, indica la revisión.
Corrige `../rune-desktop-guidelines/PROMPT.md` solo si el aprendizaje es
reutilizable por varias aplicaciones; lo propio de Cajonera va en `docs/`. No
publiques rutas locales, datos privados ni mediciones sin contexto.

## Pendientes conocidos

- Licencia sin decidir: no hay `LICENSE`; el PKGBUILD usa
  `license=('custom')`.
- Empaquetado sin publicar: `url="https://example.invalid/cajonera"`,
  `sha256sums=('SKIP')` y ninguna release.
- La integración real en Plasma/Wayland (iconos, portal, udisks2, terminal)
  sigue sin verificar en el equipo objetivo.

## Integración de escritorio en Linux

Antes de crear o cambiar una integración Linux, consulta el catálogo y los candidatos de `../rune-desktop-guidelines/arquitectura-linux.md` y revisa `../desktop-platform/README.md` ([repositorio público](https://github.com/javicordero/desktop-platform)). Reutiliza el contrato existente o la API de Rune antes de duplicar código. Registra necesidades comunes en la guía; extrae solo con dos consumidores del mismo contrato. No exijas acceso privado para compilar.
