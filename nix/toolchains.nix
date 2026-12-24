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

  # Miri and wasm64 need nightly with rust-src.
  nightly = pkgs.rust-bin.selectLatestNightlyWith (
    toolchain:
      toolchain.default.override {
        extensions = ["rust-src" "miri"];
      }
  );
in {
  inherit stable dev nightly;
  miri = nightly;
  craneLib = (crane.mkLib pkgs).overrideToolchain stable;
}
