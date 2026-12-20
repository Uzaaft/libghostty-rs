{
  pkgs,
  flake-utils,
  toolchains,
}: let
  miriCommand = pkgs.writeShellApplication {
    name = "libghostty-miri";
    runtimeInputs = [toolchains.miri];
    text = ''
      cargo miri test --locked -p libghostty-vt-sys --lib
      cargo miri test --locked -p libghostty-vt --lib alloc::tests::
      # Issue #74 and mock-boundary soundness regressions (Miri aborts on first UB).
      cargo miri test --locked -p libghostty-vt --lib miri_soundness
    '';
  };
in {
  miri = flake-utils.lib.mkApp {drv = miriCommand;};
}
