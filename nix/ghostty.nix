{
  pkgs,
  ghostty,
  system,
}: let
  inherit (pkgs) stdenv;

  # Reuse Ghostty's Zig 0.17.1 and iOS process-spawning patch so drvPaths match its cache.
  zig = ghostty.inputs.zig.packages.${system}."0.17.1".overrideAttrs (prev: {
    patches =
      (prev.patches or [])
      ++ [
        (builtins.path {
          path = "${ghostty}/nix/patches/zig-0.17-ios-process-replace.patch";
          name = "zig-0.17-ios-process-replace.patch";
        })
      ];
  });

  # Use the signed universal macOS static archive; Linux uses upstream's cached build.
  lib =
    if stdenv.isDarwin
    then
      assert ghostty.rev == "58deb5fb92503433c9da25047f9e7932b0ef1a2c";
        pkgs.runCommand "libghostty-vt-1.1.0-macos" {
          src = pkgs.fetchurl {
            url = "https://release.files.ghostty.org/libghostty-vt/1.1.0/ghostty-vt-1.1.0.xcframework.zip";
            sha256 = "sha256-tfOLQ4sVKpgU7LF7l7gwPmGlZTNhMDT0SGr0OV3vI2o=";
          };
          nativeBuildInputs = [pkgs.unzip];
        } ''
          unzip -q "$src"
          slice=ghostty-vt.xcframework/macos-arm64_x86_64
          mkdir -p "$out/lib/pkgconfig"
          cp "$slice/libghostty-vt.a" "$out/lib/"
          cp -R "$slice/Headers" "$out/include"
          cat > "$out/lib/pkgconfig/libghostty-vt-static.pc" <<EOF
          prefix=$out
          libdir=\''${prefix}/lib
          includedir=\''${prefix}/include

          Name: libghostty-vt-static
          Description: Ghostty VT library (static)
          Version: 1.1.0
          Libs: -L\''${libdir} -lghostty-vt
          Cflags: -I\''${includedir}
          EOF
        ''
    else ghostty.packages.${system}.libghostty-vt;
in {
  inherit lib zig;
  debugLib = ghostty.packages.${system}.libghostty-vt-debug;
  debugNoSimdLib = ghostty.packages.${system}.libghostty-vt-debug-no-simd;
}
