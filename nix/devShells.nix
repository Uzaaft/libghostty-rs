{
  pkgs,
  toolchains,
  ghosttyPkgs,
}: let
  inherit (pkgs) lib stdenv;
  mdbookkit = pkgs.callPackage ./mdbookkit.nix {};

  default = pkgs.mkShell {
    buildInputs = [ghosttyPkgs.lib];
    packages =
      [
        toolchains.dev
        ghosttyPkgs.zig
        pkgs.nodejs
        pkgs.clang
        pkgs.libclang
        pkgs.pkg-config
      ]
      ++ lib.optionals stdenv.hostPlatform.isLinux [
        pkgs.libx11
        pkgs.libxcursor
        pkgs.libxrandr
        pkgs.libxinerama
        pkgs.libxi
        pkgs.libGL
        pkgs.libxkbcommon
        pkgs.wayland
      ];

    shellHook =
      ''
        export LIBCLANG_PATH=${pkgs.libclang.lib}/lib
      ''
      + lib.optionalString stdenv.hostPlatform.isDarwin ''
        # Strip Nix Darwin SDK wrappers so Zig detects the system Xcode SDK.
        unset SDKROOT
        unset DEVELOPER_DIR
        export PATH=$(echo "$PATH" | tr ':' '\n' | grep -v xcbuild | tr '\n' ':' | sed 's/:$//')
      ''
      + lib.optionalString stdenv.hostPlatform.isLinux ''
        # Let Ghostling find libGL and windowing libraries on Linux.
        export LD_LIBRARY_PATH="$LD_LIBRARY_PATH:${lib.makeLibraryPath [
          pkgs.libglvnd
          pkgs.wayland
          pkgs.libx11
          pkgs.libxkbcommon
          pkgs.libxi
        ]}"
      '';
  };
in {
  inherit default;

  book = pkgs.mkShell {
    inputsFrom = [default];
    packages = [
      pkgs.mdbook
      mdbookkit
    ];
  };

  # Miri and wasm64 (-Zbuild-std) share the nightly toolchain.
  nightly = pkgs.mkShell {
    packages = [toolchains.nightly ghosttyPkgs.zig pkgs.nodejs];
    MIRI_SYSROOT = "${toolchains.miriSysroot}";
  };
}
