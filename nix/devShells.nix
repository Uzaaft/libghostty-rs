{
  pkgs,
  toolchains,
  ghosttyPkgs,
}: let
  inherit (pkgs) lib stdenv;
  mdbookkit = pkgs.callPackage ./mdbookkit.nix {};
in {
  book = toolchains.craneLib.devShell {
    packages = [
      pkgs.mdbook
      mdbookkit
    ];
  };

  default = toolchains.craneLib.devShell {
    buildInputs = [ghosttyPkgs.lib];
    packages =
      [
        toolchains.dev
        ghosttyPkgs.zig
        pkgs.nodejs
        pkgs.clang
        pkgs.libclang
        pkgs.pkg-config
        pkgs.openssl
        pkgs.cmake
        pkgs.ninja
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
        export PATH=$(echo "$PATH" | tr ':' '\n' | grep -v xcbuild | tr '\n' ':')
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

  miri = pkgs.mkShell {
    packages = [toolchains.miri];
  };

  # wasm64 has no prebuilt std; reuse nightly + rust-src for -Zbuild-std.
  wasm64 = pkgs.mkShell {
    packages = [toolchains.miri ghosttyPkgs.zig pkgs.nodejs];
  };
}
