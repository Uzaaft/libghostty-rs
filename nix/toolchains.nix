{
  pkgs,
  crane,
}: let
  inherit (pkgs) lib stdenv;

  rustVersion = "1.100.0";

  rustTargets =
    ["wasm32-unknown-unknown"]
    ++ lib.optionals stdenv.isLinux [
      "x86_64-unknown-linux-gnu"
      "x86_64-unknown-linux-musl"
    ]
    ++ lib.optionals stdenv.isDarwin [
      # Needed by the dev shell for vendored iOS cargo-check.
      "aarch64-apple-ios"
      "aarch64-apple-ios-sim"
    ];

  stable = pkgs.rust-bin.stable.${rustVersion}.default;

  dev = stable.override {
    extensions = ["rust-src" "rust-analyzer"];
    targets = rustTargets;
  };

  # ASan, Miri, and wasm64 need nightly with rust-src.
  nightly = pkgs.rust-bin.selectLatestNightlyWith (
    toolchain:
      toolchain.default.override {
        extensions = ["rust-src" "miri"];
      }
  );

  miriCargoConfig = (pkgs.formats.toml {}).generate "miri-cargo-config.toml" {
    source.crates-io.replace-with = "vendored-sources";
    source.vendored-sources.directory = "${nightly}/lib/rustlib/src/rust/library/vendor";
  };

  # Prebuilt offline Miri sysroot shared by Miri checks and devShells.nightly.
  miriSysroot =
    pkgs.runCommand "miri-sysroot" {
      nativeBuildInputs = [nightly];
      CARGO_HOME = pkgs.linkFarm "miri-cargo-home" [
        {
          name = "config.toml";
          path = miriCargoConfig;
        }
      ];
      CARGO_NET_OFFLINE = "true";
      MIRI_SYSROOT = builtins.placeholder "out";
    }
    "cargo miri setup";
in {
  inherit stable dev nightly miriSysroot;
  craneLib = (crane.mkLib pkgs).overrideToolchain stable;
  craneNightlyLib = (crane.mkLib pkgs).overrideToolchain nightly;
}
