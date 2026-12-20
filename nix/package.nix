{
  pkgs,
  toolchains,
  ghosttyPkgs,
  root,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneLib;

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources root)
      (lib.fileset.fileFilter (
          file:
            file.hasExt "h"
            || file.hasExt "zig"
            || file.hasExt "zon"
            || file.hasExt "md"
            || file.hasExt "ttf"
        )
        root)
    ];
  };

  commonArgs =
    {
      pname = "libghostty-rs";
      version = "0.2.1";
      inherit src;
      strictDeps = true;
      # Enable optional `png` here so CI checks it and shares compiled deps.
      cargoExtraArgs = "--locked --features libghostty-vt/png";

      nativeBuildInputs =
        [
          pkgs.pkg-config
          pkgs.clang
        ]
        ++ lib.optionals stdenv.isDarwin [
          pkgs.cctools
          pkgs.xcbuild
        ];

      buildInputs =
        [
          ghosttyPkgs.lib
          pkgs.libclang
          pkgs.openssl
        ]
        ++ lib.optionals stdenv.isDarwin [
          pkgs.apple-sdk
          pkgs.libiconv
        ];
    }
    // lib.optionalAttrs stdenv.isDarwin {
      DEVELOPER_DIR = "${pkgs.apple-sdk}";
      SDKROOT = "${pkgs.apple-sdk.sdkroot}";
    };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;

  package = craneLib.buildPackage (
    commonArgs
    // {
      inherit cargoArtifacts;
    }
  );
in {
  inherit src commonArgs cargoArtifacts package;
}
