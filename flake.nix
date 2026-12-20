{
  description = "Rust bindings and safe API for libghostty";

  nixConfig = {
    extra-substituters = ["https://ghostty.cachix.org"];
    extra-trusted-public-keys = ["ghostty.cachix.org-1:QB389yTa6gTyneehvqG58y0WnHjQOqgnA+wBnpWWxns="];
  };

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/release-26.05";
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    zig = {
      url = "github:mitchellh/zig-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    ghostty = {
      # vt-1.1.0, pinned by commit so tag changes cannot alter the source.
      url = "github:ghostty-org/ghostty/58deb5fb92503433c9da25047f9e7932b0ef1a2c";
    };
  };

  outputs = {
    nixpkgs,
    flake-utils,
    crane,
    rust-overlay,
    zig,
    ghostty,
    ...
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [(import rust-overlay)];
        };

        toolchains = import ./nix/toolchains.nix {inherit pkgs crane;};
        ghosttyPkgs = import ./nix/ghostty.nix {inherit pkgs ghostty zig system;};
        workspace = import ./nix/package.nix {
          inherit pkgs toolchains ghosttyPkgs;
          root = ./.;
        };
      in {
        packages.default = workspace.package;

        checks = import ./nix/checks.nix {
          inherit pkgs ghostty toolchains ghosttyPkgs workspace;
        };

        apps = import ./nix/apps.nix {
          inherit pkgs flake-utils toolchains;
        };

        devShells = import ./nix/devShells.nix {
          inherit pkgs toolchains ghosttyPkgs;
        };
      }
    );
}
