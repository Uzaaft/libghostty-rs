{
  pkgs,
  flake-utils,
  toolchains,
}: let
  miriCommand = pkgs.writeShellApplication {
    name = "libghostty-miri";
    runtimeInputs = [toolchains.miri];
    text = ''
      cargo miri test --locked --workspace --lib --tests
    '';
  };
in {
  miri = flake-utils.lib.mkApp {drv = miriCommand;};
}
