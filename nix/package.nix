{
  lib,
  src,
  rustPlatform,
  pkg-config,
  makeWrapper,
  perl,
  aws-lc,
  openssl,
  sqlcipher,
  wayland,
  libxkbcommon,
  libGL,
  vulkan-loader,
  libx11,
  libxcursor,
  libxi,
  libxrandr,
  libxcb,
  fontconfig,
  dbus,
  xkeyboard_config,
  gst_all_1,
  ffmpeg,
  xdg-utils,
}:

let
  cargoToml = fromTOML (builtins.readFile (src + "/Cargo.toml"));
  runtimeLibs = [
    wayland
    libxkbcommon
    libGL
    vulkan-loader
    libx11
    libxcursor
    libxi
    libxrandr
    libxcb
    fontconfig
    dbus
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
  ];
  gstPluginPath = lib.makeSearchPath "lib/gstreamer-1.0" [
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
    gst_all_1.gst-plugins-good
    gst_all_1.gst-plugins-bad
    gst_all_1.gst-libav
  ];
in
rustPlatform.buildRustPackage {
  pname = "cajonera";
  version = cargoToml.workspace.package.version;

  inherit src;

  cargoLock = {
    lockFile = src + "/Cargo.lock";
    outputHashes = {
      "rune-0.0.1" = "sha256-VNVMgDMUkyogtntFsBrC8gwOe/v4WAhG2ArRzWlA23E=";
    };
  };

  cargoBuildFlags = [
    "--package"
    "cajonera"
    "--bin"
    "cajonera"
  ];

  # The workspace suite needs a checkout, a display and host tools. The flake
  # check builds the package; unit tests stay on `cargo test --workspace`.
  doCheck = false;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
    perl
  ];

  buildInputs = runtimeLibs ++ [
    aws-lc
    openssl
    sqlcipher
  ];

  postInstall = ''
    install -Dm644 assets/linux/cajonera.desktop \
      $out/share/applications/cajonera.desktop
    install -Dm644 assets/icons/cajonera.svg \
      $out/share/icons/hicolor/scalable/apps/cajonera.svg
    install -Dm644 assets/icons/cajonera-symbolic.svg \
      $out/share/icons/hicolor/symbolic/apps/cajonera-symbolic.svg
    for size in 16 24 32 48 64 128 256 512; do
      install -Dm644 "assets/icons/png/cajonera-$size.png" \
        "$out/share/icons/hicolor/''${size}x''${size}/apps/cajonera.png"
    done

    install -Dm644 packaging/linux/org.cajonera.fileops.policy \
      $out/share/polkit-1/actions/org.cajonera.fileops.policy
    substituteInPlace $out/share/polkit-1/actions/org.cajonera.fileops.policy \
      --replace-fail /usr/bin/cajonera $out/bin/.cajonera-wrapped

    install -Dm644 LICENSE $out/share/licenses/cajonera/LICENSE

    wrapProgram $out/bin/cajonera \
      --set CAJONERA_EXE $out/bin/cajonera \
      --prefix GST_PLUGIN_SYSTEM_PATH_1_0 : ${gstPluginPath} \
      --prefix PATH : ${lib.makeBinPath [ ffmpeg xdg-utils ]} \
      --set-default XKB_CONFIG_ROOT ${xkeyboard_config}/share/X11/xkb
  '';

  # Embed dlopen'd runtime libraries in DT_RUNPATH instead of LD_LIBRARY_PATH so
  # child apps launched via xdg-open/Open With do not inherit Nix libraries and
  # host/nixGL LD_LIBRARY_PATH overrides keep precedence.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/.cajonera-wrapped
  '';

  passthru = {
    inherit runtimeLibs gstPluginPath;
  };

  meta = {
    description = "Native file manager built with Rust and Rune";
    homepage = "https://github.com/javicordero/cajonera";
    license = lib.licenses.mit;
    mainProgram = "cajonera";
    platforms = lib.platforms.linux;
  };
}
