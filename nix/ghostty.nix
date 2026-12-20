{
  pkgs,
  ghostty,
  zig,
  system,
}: let
  inherit (pkgs) stdenv;

  # Track Ghostty's iOS process-spawning patch for Zig 0.17.
  zigPkg = zig.packages.${system}."0.17.0".overrideAttrs (prev: {
    patches =
      (prev.patches or [])
      ++ ["${ghostty}/nix/patches/zig-0.17-ios-process-replace.patch"];
  });

  sourceLib = ghostty.packages.${system}.libghostty-vt;

  # Use the signed universal macOS static archive; keep sourceLib for dylib checks.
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
    else sourceLib;
in {
  inherit sourceLib lib;
  zig = zigPkg;
}
