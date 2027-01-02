# AGENTS.md — Cajonera

Conserva el método en `scripts/measure.sh` y `docs/performance.md`. Valida con `scripts/measure.sh --check`. Los datos históricos del equipo Windows no corresponden al Pavilion.

Para las tareas comunes consulta `../mypc-engineering/AGENTS.md` · `../mypc-platform/projects/cajonera/`. La compilación debe funcionar sin este repositorio privado.

Reglas de trabajo del repositorio. El producto, la especificación y el estado
viven en `docs/features.md`, `docs/architecture.md`, `docs/design.md` y
`docs/shortcuts.md`.

## Arquitectura real

- Workspace Cargo con cuatro crates: `crates/cajonera-core` (servicios y
  contratos del núcleo: `fs`, `fsops`, `nav`, `search`, `thumb`, `watch`,
  `config`, sesión y plataforma Linux; sin Rune, GPU ni ventana),
  `crates/cajonera` (aplicación Rune, vistas y binario `cajonera`),
  `crates/cajonera-mmap` (mapas de solo lectura de archivos inmutables; aísla
  el `unsafe` que el núcleo prohíbe) y
  `crates/cajonera-winshare` (puentes aislados de shell en Windows: Share UI
  y miniaturas), además de las crates locales vendored en
  `vendor/rune-settings` y `vendor/rune-updater`.
- Rust **1.100.1** fijado en `rust-toolchain.toml`; edición 2024,
  `rust-version = "1.100"` y resolver 3. La versión del workspace en
  `Cargo.toml` es `0.6.5`.
- Rune se fija con una sola revisión,
  `36b98c2d02782d209774e35ad6b7cc9a9741c94d`, en `[workspace.dependencies]`
  de `Cargo.toml`, en `crates/cajonera/Cargo.toml` (`rune-kit`) y en
  `vendor/rune-settings/Cargo.toml` (sin `[patch.crates-io]` en esta
  revisión). No mezcles URLs ni revisiones.
- Objetivo principal: Arch Linux + KDE Plasma + Wayland. Windows x64 también
  es objetivo de compilación y empaquetado (instalador Inno por usuario y ZIP
  portable) con validación nativa realizada, y **macOS (Apple Silicon
  `aarch64` e Intel `x86_64`)** es objetivo activo (soporte experimental con
  empaquetado `.app` en ZIP e instalador por usuario).
- **Regla multiplataforma (Linux, Windows y macOS):** cualquier funcionalidad,
  vista, atajo o integración de sistema nueva debe tener en cuenta las tres
  plataformas desde el principio:
  - Evita `#[cfg(any(windows, target_os = "linux"))]` cuando la funcionalidad
    ya exista en macOS (por ejemplo Papelera integrada, vistas por carpeta,
    volúmenes o explorador predeterminado).
  - En atajos y etiquetas de UI, usa `⌘` como modificador principal en macOS y
    respeta los atajos propios del sistema (p. ej. `⌘⇧.` para archivos ocultos
    y no secuestrar `⌘H` por defecto).
  - Al tocar `cajonera-core` o integración de plataforma, comprueba al menos
    `cargo check -p cajonera-core --target aarch64-apple-darwin` y
    `--target x86_64-apple-darwin` (o ejecuta `.github/workflows/macos.yml`).
- Hay workflows de CI y release en `.github/workflows/`; las puertas locales se
  ejecutan a mano. No afirmes que CI esté en verde sin una ejecución real.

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
- Flake Nix (Linux): `nix build`, `nix run`, `nix develop`.
- Empaquetado Linux: `packaging/linux/build-{tarball,deb,rpm,appimage}.sh`
  (salida en `packaging/linux/out/`); instalador Windows:
  `packaging/build-installer.ps1` (salida en `packaging/out/`); empaquetado
  e instalador macOS: `packaging/macos/build.sh` y
  `packaging/macos/install.sh` (salida en `packaging/out/`). Ver
  `packaging/README.md`; los artefactos no se versionan.

## Iconos y cabecera del README

- El icono oficial es `../mypc-platform/projects/cajonera/identity/icon.png`.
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
  en inglés (`README.md`), español (`README.es.md`) y en `README.<tag>.md` para
  fr, de, it, pt-BR, zh-CN, zh-TW, ja y ko: mantén los diez con los mismos
  comandos, alcance, límites y enlaces, y revisa las anclas.
- Las animaciones de `docs/assets/features/` y el banner común
  `mypc-suite.webp` se usan en todos los README; su procedencia está en
  `docs/assets/README.md`. Usa solo datos de demostración.
- Los estudios de otras aplicaciones, repositorios o publicaciones no se
  guardan ni se citan aquí, tampoco en código o commits: este repositorio es
  público. Van a `../mypc-platform/projects/cajonera/research/`. Describe solo
  la decisión propia. Se conservan las dependencias, la compatibilidad con
  otros programas y las licencias obligatorias.

## Flujo Git y PRs (GitHub Flow)

- `main` está protegida: sin pushes directos, sin force-push y sin rama `dev`
  permanente.
- Todo cambio parte de una rama corta o worktree desde `origin/main`
  (`feat/...`, `fix/...`, `perf/...`, `refactor/...`, `docs/...`, `build/...`)
  y entra por Pull Request hacia `main` (Squash and merge o Rebase and merge;
  evita merges de `main` hacia atrás, usa `git rebase origin/main` si hace
  falta).
- Tras mergear la PR (GitHub borra la rama remota), elimina inmediatamente el
  worktree y la rama local (`git worktree remove`, `git branch -d`,
  `git worktree prune`).
- Releases por PR de release a `main` + tag anotado (`vX.Y.Z` o
  `vX.Y.Z-rc.N`). Hotfixes urgentes con rama puntual `release/X.Y` desde el
  tag afectado solo cuando `main` ya lleve cambios no publicables, con
  cherry-pick de vuelta a `main` y borrado posterior.

## Commits

- Un commit por cambio lógico, con prefijo cuando aclare el área
  (`docs:`, `feat(ui):`, `refactor(app):`). El historial mezcla mensajes en
  inglés y español; escribe un mensaje claro y concreto.
- Antes de commitear: `git status --short --branch`, `git diff --check` y las
  puertas de arriba.
- Añade archivos por ruta; no uses `git add -A` ni incluyas cambios de otros
  agentes. Mantén los commits de documentación separados de los de código.
- No firmes ni atribuyas coautoría a ningún agente o modelo de IA: ni
  `Co-Authored-By` (Claude, Cursor, Grok, Codex, Gemini, bots o agentes
  automáticos) en los commits ni «Generated with …» en commits, PR o notas
  de versión, tampoco al reutilizar o fusionar mensajes que ya lo lleven.
  Conserva solo a los coautores humanos.

## Pendientes conocidos

- Licencia MIT desde 0.2.0 (`LICENSE` en la raíz; el PKGBUILD usa
  `license=('MIT')`).
- Empaquetado Arch local sin publicar (`sha256sums=('SKIP')`); las releases
  de GitHub (0.1.0, 0.2.0) se publican con el workflow o a mano cuando
  Actions está bloqueado por facturación.
- La integración real en Plasma/Wayland (iconos, portal, udisks2, terminal)
  sigue sin verificar en el equipo objetivo.
