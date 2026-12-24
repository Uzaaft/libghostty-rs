{
  pkgs,
  toolchains,
  ghosttyPkgs,
  workspace,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) craneLib;
  inherit (workspace) commonArgs;

  valgrindFlags = "--tool=memcheck --leak-check=full --show-leak-kinds=definite,indirect --errors-for-leak-kinds=definite,indirect --track-origins=yes";
  runnerVar = "CARGO_TARGET_${
    lib.toUpper (builtins.replaceStrings ["-"] ["_"] stdenv.hostPlatform.rust.rustcTarget)
  }_RUNNER";
in
  # Checks Rust and no-SIMD Debug libghostty machine code for memory errors and leaks.
  # x86_64-linux only: Valgrind 3.26 + glibc 2.42 aborts libtest's calloc on aarch64-linux.
  lib.optionalAttrs (stdenv.hostPlatform.system == "x86_64-linux") {
    cargo-valgrind = craneLib.cargoTest (
      commonArgs
      // {
        pname = "${commonArgs.pname}-valgrind";
        cargoArtifacts = null;
        CARGO_PROFILE = "dev";
        doInstallCargoArtifacts = false;
        nativeBuildInputs = commonArgs.nativeBuildInputs ++ [pkgs.valgrind];
        buildInputs = [ghosttyPkgs.debugNoSimdLib] ++ lib.remove ghosttyPkgs.lib commonArgs.buildInputs;
        cargoExtraArgs = "--locked --features libghostty-vt/allocator_api,libghostty-vt/png,libghostty-vt/log,libghostty-vt/tracing";
        cargoTestExtraArgs = "--workspace --all-targets -- --test-threads=1";
        ${runnerVar} = "valgrind ${valgrindFlags} --error-exitcode=1";
      }
    );
  }
