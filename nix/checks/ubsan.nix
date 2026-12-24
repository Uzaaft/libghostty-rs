{
  pkgs,
  toolchains,
  ghosttyPkgs,
  workspace,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneLib;
  inherit (workspace) commonArgs;

  cargoExtraArgs = "--locked --features libghostty-vt/allocator_api,libghostty-vt/png,libghostty-vt/log,libghostty-vt/tracing";
in
  # Dev profile + Debug libghostty (Zig safety checks and -fsanitize-c=full).
  # Linux-only: Ghostty's cachix omits macOS debug builds.
  lib.optionalAttrs stdenv.isLinux {
    cargo-test-ubsan = craneLib.mkCargoDerivation (
      commonArgs
      // {
        pname = "${commonArgs.pname}-ubsan";
        inherit cargoExtraArgs;
        cargoArtifacts = null;
        CARGO_PROFILE = "dev";
        doCheck = true;
        doInstallCargoArtifacts = false;
        buildInputs = [ghosttyPkgs.debugLib] ++ lib.remove ghosttyPkgs.lib commonArgs.buildInputs;
        buildPhaseCargoCommand = "";
        checkPhaseCargoCommand = ''
          cargoWithProfile test ${cargoExtraArgs} --workspace --all-targets
          cargoWithProfile test ${cargoExtraArgs} -p libghostty-vt --doc
        '';
      }
    );
  }
