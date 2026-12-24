{
  pkgs,
  toolchains,
  ghosttyPkgs,
  workspace,
  root,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneLib;
  inherit (workspace) src commonArgs cargoArtifacts package;

  nixSrc = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/flake.nix")
      (root + "/nix")
    ];
  };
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

    nix-fmt =
      pkgs.runCommand "nix-fmt" {
        nativeBuildInputs = [pkgs.alejandra];
      } ''
        alejandra --check ${nixSrc}/flake.nix ${nixSrc}/nix
        touch $out
      '';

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
  // import ./miri.nix {inherit pkgs toolchains workspace;}
  // import ./asan.nix {inherit pkgs toolchains workspace;}
  // import ./ubsan.nix {inherit pkgs toolchains ghosttyPkgs workspace;}
  // import ./valgrind.nix {inherit pkgs toolchains ghosttyPkgs workspace;}
