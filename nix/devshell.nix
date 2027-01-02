{
  lib,
  mkShell,
  cajonera,
  rustc,
  cargo,
  rustfmt,
  clippy,
  rust-analyzer,
  rustPlatform,
  ffmpeg,
  xdg-utils,
  xkeyboard_config,
}:

mkShell {
  inputsFrom = [ cajonera ];
  packages = [
    rustc
    cargo
    rustfmt
    clippy
    rust-analyzer
    ffmpeg
    xdg-utils
  ];
  RUST_SRC_PATH = rustPlatform.rustLibSrc;
  shellHook = ''
    export LD_LIBRARY_PATH="${lib.makeLibraryPath cajonera.runtimeLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export GST_PLUGIN_SYSTEM_PATH_1_0="${cajonera.gstPluginPath}''${GST_PLUGIN_SYSTEM_PATH_1_0:+:$GST_PLUGIN_SYSTEM_PATH_1_0}"
    export XKB_CONFIG_ROOT="''${XKB_CONFIG_ROOT:-${xkeyboard_config}/share/X11/xkb}"
  '';
}
