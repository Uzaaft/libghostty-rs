{
  pkgs,
  ghostty,
  toolchains,
  ghosttyPkgs,
  workspace,
}: let
  inherit (pkgs) lib;
  inherit (toolchains) craneLib craneCheckLib;
  inherit (workspace) src commonArgs cargoArtifacts package;
in {
  default = package;

  cargo-check = craneLib.mkCargoDerivation (
    commonArgs
    // {
      inherit cargoArtifacts;
      pnameSuffix = "-check";
      buildPhaseCargoCommand = "cargoWithProfile check ${commonArgs.cargoExtraArgs} --workspace --all-targets";
    }
  );

  cargo-clippy = craneCheckLib.cargoClippy (
    commonArgs
    // {
      inherit cargoArtifacts;
      cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
    }
  );

  cargo-doc = craneCheckLib.cargoDoc (
    commonArgs
    // {
      inherit cargoArtifacts;
      cargoDocExtraArgs = "--workspace --no-deps";
      RUSTDOCFLAGS = "-D warnings";
    }
  );

  # Verify checked-in bindings and build.rs commit/version match the Ghostty pin.
  bindings-fresh = craneCheckLib.mkCargoDerivation (
    commonArgs
    // {
      # Dev build of the generator is faster than unpacking release deps.
      cargoArtifacts = null;
      pnameSuffix = "-bindings";
      GHOSTTY_INCLUDE_DIR = "${ghostty}/include";
      GHOSTTY_LIB_DIR = "${lib.getDev ghosttyPkgs.lib}/lib";
      LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
      buildPhaseCargoCommand = ''
        if ! grep -qF 'const GHOSTTY_COMMIT: &str = "${ghostty.rev}";' \
          crates/libghostty-vt-sys/build.rs; then
          echo "error: the Ghostty pin in flake.nix (${ghostty.rev}) does not" >&2
          echo "match GHOSTTY_COMMIT in crates/libghostty-vt-sys/build.rs." >&2
          echo "Bump both to the same commit." >&2
          exit 1
        fi
        release_version=$(sed -n 's/^#define GHOSTTY_VT_VERSION "\([^"]*\)"$/\1/p' \
          ${ghostty}/include/ghostty/vt/version.h)
        if [ -z "$release_version" ] || ! grep -qFx \
          "const GHOSTTY_VERSION: &str = \"$release_version\";" \
          crates/libghostty-vt-sys/build.rs; then
          echo "error: GHOSTTY_VERSION in build.rs must match the pinned Ghostty headers ($release_version)." >&2
          echo "Update the release version and download checksums together." >&2
          exit 1
        fi
        # Avoid commonArgs.cargoExtraArgs: cargo rejects libghostty-vt features with -p libghostty-vt-sys.
        cargo run --locked -p libghostty-vt-sys \
          --features libghostty-vt-sys/bindgen-tool --bin gen-bindings
        cargo fmt -p libghostty-vt-sys
        for file in bindings.rs layouts.rs; do
          if ! diff -u ${src}/crates/libghostty-vt-sys/src/$file \
            crates/libghostty-vt-sys/src/$file; then
            echo "error: crates/libghostty-vt-sys/src/$file is out of date." >&2
            echo "Regenerate it from the dev shell with:" >&2
            echo "  cargo run -p libghostty-vt-sys --features bindgen-tool --bin gen-bindings && cargo fmt -p libghostty-vt-sys" >&2
            exit 1
          fi
        done
      '';
      doInstallCargoArtifacts = false;
      installPhaseCommand = "touch $out";
    }
  );

  cargo-fmt = craneCheckLib.cargoFmt {
    pname = "libghostty-rs";
    version = "0.2.1";
    inherit src;
  };

  cargo-test = craneLib.cargoTest (
    commonArgs
    // {
      inherit cargoArtifacts;
      cargoTestExtraArgs = "--workspace --all-targets";
    }
  );

  # `--all-targets` skips doctests; exclude -sys (its C header docs aren't Rust).
  cargo-doctest = craneLib.cargoTest (
    commonArgs
    // {
      inherit cargoArtifacts;
      pnameSuffix = "-doctest";
      cargoTestExtraArgs = "-p libghostty-vt --doc";
    }
  );

  # Exercise dynamic linking; on macOS build upstream's dylib instead of the static archive.
  cargo-test-dynamic = craneLib.cargoTest (
    commonArgs
    // {
      inherit cargoArtifacts;
      buildInputs = map (input:
        if input == ghosttyPkgs.lib
        then ghosttyPkgs.sourceLib
        else input)
      commonArgs.buildInputs;
      cargoExtraArgs = "${commonArgs.cargoExtraArgs} --features libghostty-vt-sys/link-dynamic";
      cargoTestExtraArgs = "--workspace --all-targets";
    }
  );
}
