{
  pkgs,
  toolchains,
  workspace,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneNightlyLib miriSysroot;
  inherit (workspace) src commonArgs;

  mkMiriCheck = {
    pnameSuffix,
    extraArgs ? {},
  }:
    craneNightlyLib.mkCargoDerivation (
      {
        inherit (commonArgs) pname version;
        inherit pnameSuffix src;
        strictDeps = true;
        cargoArtifacts = null;
        doCheck = true;
        doInstallCargoArtifacts = false;
        MIRI_SYSROOT = "${miriSysroot}";
        buildPhaseCargoCommand = "";
        checkPhaseCargoCommand = ''
          cargo miri test --locked --workspace --lib --tests
        '';
      }
      // extraArgs
    );
in
  # Rust-owned seams under Stacked and Tree Borrows; no native Ghostty deps.
  # x86_64-linux only so aarch64-linux and macOS don't pull nightly Rust.
  lib.optionalAttrs (stdenv.hostPlatform.system == "x86_64-linux") {
    cargo-miri = mkMiriCheck {pnameSuffix = "-miri";};
    cargo-miri-tree-borrows = mkMiriCheck {
      pnameSuffix = "-miri-tree-borrows";
      extraArgs.MIRIFLAGS = "-Zmiri-tree-borrows";
    };
  }
