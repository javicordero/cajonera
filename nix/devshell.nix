{
  mkShell,
  cajonera,
  rustc,
  cargo,
  rustfmt,
  clippy,
  rust-analyzer,
  rustPlatform,
  pkg-config,
  libxkbcommon,
  wayland,
  vulkan-loader,
  libGL,
}:

mkShell {
  inputsFrom = [ cajonera ];
  packages = [
    rustc
    cargo
    rustfmt
    clippy
    rust-analyzer
    pkg-config
    libxkbcommon
    wayland
    vulkan-loader
    libGL
  ];
  RUST_SRC_PATH = rustPlatform.rustLibSrc;
}
