{
  pkgs,
  toolchains,
  workspace,
}: let
  inherit (pkgs) lib stdenv;
  inherit (toolchains) nightly craneNightlyLib;
  inherit (workspace) src commonArgs;

  workspaceRegistries = craneNightlyLib.vendorCargoRegistries {
    inherit (craneNightlyLib.findCargoFiles src) cargoConfigs;
    lockPackages = (builtins.fromTOML (builtins.readFile "${src}/Cargo.lock")).package;
  };

  # Merge workspace crates and nightly rust-src std deps so -Zbuild-std runs offline.
  cargoVendorDir = pkgs.symlinkJoin {
    name = "vendor-cargo-deps-with-std";
    paths =
      (builtins.attrValues workspaceRegistries.sources)
      ++ ["${nightly}/lib/rustlib/src/rust/library/vendor"];
  };

  asanArgs =
    commonArgs
    // {
      pname = "${commonArgs.pname}-asan";
      inherit cargoVendorDir;
      CARGO_PROFILE = "dev";
      # Provide llvm-symbolizer for symbolized ASan/LSan traces.
      nativeBuildInputs = commonArgs.nativeBuildInputs ++ [pkgs.llvm];
      RUSTFLAGS = "-Zsanitizer=address";
      RUSTDOCFLAGS = "-Zsanitizer=address";
      ASAN_OPTIONS = "detect_leaks=1:detect_stack_use_after_return=1:strict_string_checks=1";
      # --target is required by -Zbuild-std and keeps ASan off host build scripts.
      cargoExtraArgs = "--locked -Zbuild-std --target ${stdenv.hostPlatform.rust.rustcTarget} --features libghostty-vt/allocator_api,libghostty-vt/png,libghostty-vt/log,libghostty-vt/tracing";
    };

  asanArtifacts = craneNightlyLib.buildDepsOnly asanArgs;
in
  # Instruments Rust + rebuilt std (Zig lacks ASan); links release libghostty to avoid UBSan symbol clashes.
  # x86_64-linux only so aarch64-linux and macOS don't pull nightly Rust.
  lib.optionalAttrs (stdenv.hostPlatform.system == "x86_64-linux") {
    cargo-asan = craneNightlyLib.mkCargoDerivation (
      asanArgs
      // {
        cargoArtifacts = asanArtifacts;
        doCheck = true;
        doInstallCargoArtifacts = false;
        buildPhaseCargoCommand = "";
        checkPhaseCargoCommand = ''
          cargoWithProfile test ${asanArgs.cargoExtraArgs} --workspace --lib --tests
          cargoWithProfile test ${asanArgs.cargoExtraArgs} -p libghostty-vt --doc
        '';
      }
    );
  }
