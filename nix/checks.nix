{
  pkgs,
  toolchains,
  workspace,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneLib;
  inherit (workspace) src commonArgs cargoArtifacts package;
in
  {
    default = package;

    cargo-clippy = craneLib.cargoClippy (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
      }
    );

    cargo-doc = craneLib.cargoDoc (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoDocExtraArgs = "--workspace --no-deps";
        RUSTDOCFLAGS = "-D warnings";
      }
    );

    cargo-fmt = craneLib.cargoFmt {
      inherit (commonArgs) pname version;
      inherit src;
    };

    cargo-test = craneLib.cargoTest (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoTestExtraArgs = "--workspace --all-targets";
      }
    );

    cargo-doctest = craneLib.cargoDocTest (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoTestExtraArgs = "-p libghostty-vt";
      }
    );
  }
  // lib.optionalAttrs stdenv.isLinux {
    # Exercise dynamic linking on Linux (macOS uses the static xcframework archive; Windows tests link-dynamic separately).
    cargo-test-dynamic = craneLib.cargoTest (
      commonArgs
      // {
        inherit cargoArtifacts;
        cargoExtraArgs = "${commonArgs.cargoExtraArgs} --features libghostty-vt-sys/link-dynamic";
        cargoTestExtraArgs = "--workspace --all-targets";
      }
    );
  }
