{
  pkgs,
  toolchains,
  ghosttyPkgs,
  root,
}: let
  inherit (pkgs) lib;
  inherit (toolchains) craneLib;

  src = lib.fileset.toSource {
    inherit root;
    fileset = craneLib.fileset.commonCargoSources root;
  };

  commonArgs = {
    pname = "libghostty-rs";
    inherit ((craneLib.crateNameFromCargoToml {cargoToml = root + "/Cargo.toml";})) version;
    inherit src;
    strictDeps = true;
    # Enable optional `png` here so CI checks it and shares compiled deps.
    cargoExtraArgs = "--locked --features libghostty-vt/png";
    nativeBuildInputs = [pkgs.pkg-config];
    buildInputs = [ghosttyPkgs.lib];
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
