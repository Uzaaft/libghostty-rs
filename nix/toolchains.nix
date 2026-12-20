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

  # Carry cross targets so crane's devShell doesn't shadow dev's sysroot.
  build = pkgs.rust-bin.stable.${rustVersion}.minimal.override {
    targets = rustTargets;
  };

  check = pkgs.rust-bin.stable.${rustVersion}.default.override {
    extensions = ["clippy" "rustfmt"];
  };

  dev = pkgs.rust-bin.stable.${rustVersion}.default.override {
    extensions = ["rust-src" "rust-std" "clippy" "rustfmt" "rust-analyzer"];
    targets = rustTargets;
  };

  miri = pkgs.rust-bin.selectLatestNightlyWith (
    toolchain:
      toolchain.default.override {
        extensions = ["rust-src" "rust-std" "miri"];
        targets = rustTargets;
      }
  );
in {
  inherit build check dev miri;
  craneLib = (crane.mkLib pkgs).overrideToolchain build;
  craneCheckLib = (crane.mkLib pkgs).overrideToolchain check;
}
