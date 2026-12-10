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
      # vt-1.0.2, pinned by commit so tag changes cannot alter the source.
      url = "github:ghostty-org/ghostty/573c4a21e02311ae87844af26b6a7a179f82858e";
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

        rustVersion = "1.100.0";
        # crane's devShell puts this toolchain's cargo/rustc ahead of the
        # devToolchain in packages, so it must carry the cross targets too or
        # its sysroot (without their std) shadows the devToolchain's.
        buildToolchain = pkgs.rust-bin.stable.${rustVersion}.minimal.override {
          targets = rustTargets;
        };
        rustTargets =
          ["wasm32-unknown-unknown"]
          ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
            "x86_64-unknown-linux-gnu"
            "x86_64-unknown-linux-musl"
          ]
          ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
            # iOS builds go through the vendored zig xcframework path and
            # need the target's std so the dev shell can cargo-check them.
            "aarch64-apple-ios"
            "aarch64-apple-ios-sim"
          ];

        checkToolchain = pkgs.rust-bin.stable.${rustVersion}.default.override {
          extensions = ["clippy" "rustfmt"];
        };

        devToolchain = pkgs.rust-bin.stable.${rustVersion}.default.override {
          extensions = ["rust-src" "rust-std" "clippy" "rustfmt" "rust-analyzer"];
          targets = rustTargets;
        };

        # ASan, Miri and wasm64 need nightly and rust-src.
        nightlyToolchain = pkgs.rust-bin.selectLatestNightlyWith (
          toolchain:
            toolchain.default.override {
              extensions = ["rust-src" "rust-std" "miri"];
              targets = rustTargets;
            }
        );

        craneLib = (crane.mkLib pkgs).overrideToolchain buildToolchain;
        craneCheckLib = (crane.mkLib pkgs).overrideToolchain checkToolchain;
        unfilteredRoot = ./.;

        # Ghostty patches Zig 0.17 so cross-compiling C sources for iOS does
        # not instantiate process spawning code iOS lacks. Take the patch from
        # the pinned ghostty input so it tracks the version we build against.
        zigPkg = zig.packages.${system}."0.17.0".overrideAttrs (previousAttrs: {
          patches =
            (previousAttrs.patches or [])
            ++ ["${ghostty}/nix/patches/zig-0.17-ios-process-replace.patch"];
        });
        ghosttySourceLib = ghostty.packages.${system}.libghostty-vt;
        # The release contains a universal macOS archive, but no dylib. Keep
        # the upstream derivation for dynamic-link coverage and use the signed
        # release's checksum for ordinary static builds. Tie it to the source
        # pin so a later bindings bump cannot silently use an older archive.
        ghosttyLib =
          if pkgs.stdenv.isDarwin
          then
            assert ghostty.rev == "573c4a21e02311ae87844af26b6a7a179f82858e";
              pkgs.runCommand "libghostty-vt-1.0.2-macos" {
                src = pkgs.fetchurl {
                  url = "https://release.files.ghostty.org/libghostty-vt/1.0.2/ghostty-vt-1.0.2.xcframework.zip";
                  sha256 = "sha256-FUdyCc6GrRyUTyF+klyErPeW7MUaunqTWqoad2mJC9Y=";
                };
                nativeBuildInputs = [pkgs.unzip];
              } ''
                unzip -q "$src"
                slice=ghostty-vt.xcframework/macos-arm64_x86_64
                mkdir -p "$out/lib/pkgconfig"
                cp "$slice/libghostty-vt.a" "$out/lib/"
                cp -R "$slice/Headers" "$out/include"
                cat > "$out/lib/pkgconfig/libghostty-vt-static.pc" <<EOF
                prefix=$out
                libdir=\''${prefix}/lib
                includedir=\''${prefix}/include

                Name: libghostty-vt-static
                Description: Ghostty VT library (static)
                Version: 1.0.2
                Libs: -L\''${libdir} -lghostty-vt
                Cflags: -I\''${includedir}
                EOF
              ''
          else ghosttySourceLib;

        ghosttyDebugLib = ghostty.packages.${system}.libghostty-vt-debug;

        miriCommand = pkgs.writeShellApplication {
          name = "libghostty-miri";
          runtimeInputs = [nightlyToolchain];
          text = ''
            # Only the bug regressions: clipboard bytes, reader initialization,
            # unknown effect tags, and callback userdata across moves and nested
            # dispatch. Native tests run against real Ghostty separately; only
            # Miri can construct the partially initialized unknown-tag requests.
            for flags in "" "-Zmiri-tree-borrows"; do
              MIRIFLAGS="$flags" cargo miri test --locked -p libghostty-vt --lib soundness_tests::
            done
          '';
        };

        # Zig cannot be instrumented with ASan. This checks Rust's accesses
        # to malloc-backed Ghostty allocations, and leaks on Linux, but not
        # Ghostty's own accesses or its directly mapped terminal pages.
        asanCommand = pkgs.writeShellApplication {
          name = "libghostty-asan";
          runtimeInputs =
            [nightlyToolchain pkgs.pkg-config]
            ++ pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.stdenv.cc pkgs.llvm];
          text = ''
            # Keep ASan separate from the Debug library's UBSan runtime,
            # whose weak handlers ASan would replace.
            export PKG_CONFIG_PATH=${pkgs.lib.getDev ghosttyLib}/lib/pkgconfig
            export RUSTFLAGS=-Zsanitizer=address
            export RUSTDOCFLAGS=-Zsanitizer=address
            # Rebuild std too. An explicit target keeps sanitizer flags away
            # from host build scripts and is required by -Zbuild-std.
            args=(
              --locked -Zbuild-std --target "$(rustc --print host-tuple)"
              --features libghostty-vt-sys/pkg-config --features libghostty-vt/png
            )
            cargo test "''${args[@]}" -p libghostty-vt-sys -p libghostty-vt --lib --tests
            cargo test "''${args[@]}" -p libghostty-vt --doc
          '';
        };

        src = pkgs.lib.fileset.toSource {
          root = unfilteredRoot;
          fileset = pkgs.lib.fileset.unions [
            (craneLib.fileset.commonCargoSources unfilteredRoot)
            (pkgs.lib.fileset.fileFilter (
              file:
                file.hasExt "h"
                || file.hasExt "zig"
                || file.hasExt "zon"
                || file.hasExt "md"
                || file.hasExt "ttf"
            ) unfilteredRoot)
          ];
        };

        commonArgs =
          {
            pname = "libghostty-rs";
            version = "0.2.1";
            inherit src;
            strictDeps = true;
            # No workspace member enables the optional `png` feature, so turn it
            # on here; otherwise the PNG decoder is never type-checked, linted,
            # doc-checked or tested in CI. Setting it in the shared arguments
            # also builds the dependency artifacts with it, so the checks
            # below don't each rebuild png and its dependencies.
            cargoExtraArgs = "--locked --features libghostty-vt/png";

            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.clang
            ] ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
              pkgs.cctools
              pkgs.xcbuild
            ];

            buildInputs =
              [
                ghosttyLib
                pkgs.libclang
                pkgs.openssl
              ]
              ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
                pkgs.apple-sdk
                pkgs.libiconv
              ];
          }
          // pkgs.lib.optionalAttrs pkgs.stdenv.isDarwin {
            DEVELOPER_DIR = "${pkgs.apple-sdk}";
            SDKROOT = "${pkgs.apple-sdk.sdkroot}";
          };

        cargoArtifacts = craneLib.buildDepsOnly commonArgs;

        application = craneLib.buildPackage (
          commonArgs
          // {
            inherit cargoArtifacts;
          }
        );

        mdbookkit = pkgs.callPackage ./nix/mdbookkit.nix { };
      in {
        packages.default = application;

        checks = {
          default = application;

          cargo-check = craneLib.mkCargoDerivation (
            commonArgs
            // {
              inherit cargoArtifacts;
              pnameSuffix = "-check";
              buildPhaseCargoCommand = "cargoWithProfile check ${commonArgs.cargoExtraArgs} --workspace --all-targets";
            }
          );

          cargo-clippy = craneCheckLib.cargoClippy (
            commonArgs
            // {
              inherit cargoArtifacts;
              # Without denying warnings, clippy findings never fail CI.
              cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
            }
          );

          cargo-doc = craneCheckLib.cargoDoc (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoDocExtraArgs = "--workspace --no-deps";
              RUSTDOCFLAGS = "-D warnings";
            }
          );

          # Regenerate the bindings from the pinned Ghostty headers and fail if
          # they differ from the checked-in ones. Use the pinned source headers
          # with the installed library, without compiling Ghostty again.
          #
          # Cargo downloads releases, while Nix uses a source revision. Check
          # both the revision and its header version so a bindings bump cannot
          # leave Cargo downloading an older release with matching old hashes.
          bindings-fresh = craneCheckLib.mkCargoDerivation (
            commonArgs
            // {
              # The shared deps are built without the bindgen-tool feature and in
              # the release profile, so they would be unpacked and then ignored.
              # A dev build of just the generator is quicker than a release one.
              cargoArtifacts = null;
              pnameSuffix = "-bindings";
              GHOSTTY_INCLUDE_DIR = "${ghostty}/include";
              GHOSTTY_LIB_DIR = "${pkgs.lib.getDev ghosttyLib}/lib";
              LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
              buildPhaseCargoCommand = ''
                if ! grep -qF 'const GHOSTTY_COMMIT: &str = "${ghostty.rev}";' \
                  crates/libghostty-vt-sys/build.rs; then
                  echo "error: the Ghostty pin in flake.nix (${ghostty.rev}) does not" >&2
                  echo "match GHOSTTY_COMMIT in crates/libghostty-vt-sys/build.rs." >&2
                  echo "Bump both to the same commit." >&2
                  exit 1
                fi
                release_version=$(sed -n 's/^#define GHOSTTY_VT_VERSION "\([^"]*\)"$/\1/p' \
                  ${ghostty}/include/ghostty/vt/version.h)
                if [ -z "$release_version" ] || ! grep -qFx \
                  "const GHOSTTY_VERSION: &str = \"$release_version\";" \
                  crates/libghostty-vt-sys/build.rs; then
                  echo "error: GHOSTTY_VERSION in build.rs must match the pinned Ghostty headers ($release_version)." >&2
                  echo "Update the release version and download checksums together." >&2
                  exit 1
                fi
                # Not commonArgs.cargoExtraArgs: it also enables libghostty-vt
                # features, which cargo rejects with only the -sys crate selected.
                cargo run --locked -p libghostty-vt-sys \
                  --features libghostty-vt-sys/bindgen-tool --bin gen-bindings
                cargo fmt -p libghostty-vt-sys
                for file in bindings.rs layouts.rs; do
                  if ! diff -u ${src}/crates/libghostty-vt-sys/src/$file \
                    crates/libghostty-vt-sys/src/$file; then
                    echo "error: crates/libghostty-vt-sys/src/$file is out of date." >&2
                    echo "Regenerate it from the dev shell with:" >&2
                    echo "  cargo run -p libghostty-vt-sys --features bindgen-tool --bin gen-bindings && cargo fmt -p libghostty-vt-sys" >&2
                    exit 1
                  fi
                done
              '';
              doInstallCargoArtifacts = false;
              installPhaseCommand = "touch $out";
            }
          );

          cargo-fmt = craneCheckLib.cargoFmt {
            pname = "libghostty-rs";
            version = "0.2.1";
            inherit src;
          };

          cargo-test = craneLib.cargoTest (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoTestExtraArgs = "--workspace --all-targets";
            }
          );

          # Rust's dev checks and Zig's Debug safety checks cover their own
          # code; Ghostty's participating C/C++ sources use UBSan. Neither
          # rustc nor Zig offers UBSan instrumentation for its own language.
          cargo-test-ubsan = craneLib.mkCargoDerivation (
            commonArgs
            // {
              cargoArtifacts = null;
              pnameSuffix = "-ubsan";
              CARGO_PROFILE = "dev";
              buildInputs = [ghosttyDebugLib] ++ pkgs.lib.remove ghosttyLib commonArgs.buildInputs;
              buildPhaseCargoCommand = ''
                cargoWithProfile test ${commonArgs.cargoExtraArgs} --workspace --all-targets
                cargoWithProfile test ${commonArgs.cargoExtraArgs} -p libghostty-vt --doc
              '';
              doInstallCargoArtifacts = false;
              installPhaseCommand = "touch $out";
            }
          );

          # `--all-targets` does not include doctests, so run them separately.
          # Only for the safe crate: the -sys bindings carry C header comments
          # that rustdoc would otherwise try to compile as Rust.
          cargo-doctest = craneLib.cargoTest (
            commonArgs
            // {
              inherit cargoArtifacts;
              pnameSuffix = "-doctest";
              cargoTestExtraArgs = "-p libghostty-vt --doc";
            }
          );

          # Upstream ghostty exercises both link modes in CI, so run the test
          # suite against the shared library as well. Cargo adds the emitted
          # link-search paths to the test binaries' library path, so the
          # ghostty .so is found at runtime.
          cargo-test-dynamic = craneLib.cargoTest (
            commonArgs
            // {
              inherit cargoArtifacts;
              # The Apple release has no shared library. Build upstream's
              # dylib only for this check, not for every static consumer.
              buildInputs = map (input:
                if input == ghosttyLib
                then ghosttySourceLib
                else input)
              commonArgs.buildInputs;
              cargoExtraArgs = "${commonArgs.cargoExtraArgs} --features libghostty-vt-sys/link-dynamic";
              cargoTestExtraArgs = "--workspace --all-targets";
            }
          );
        };

        apps.asan = flake-utils.lib.mkApp {
          drv = asanCommand;
        };

        apps.miri = flake-utils.lib.mkApp {
          drv = miriCommand;
        };

        devShells.book = craneLib.devShell {
          packages = [
            pkgs.mdbook
            mdbookkit
          ];
        };

        devShells.default = craneLib.devShell {
          # Native Cargo builds discover this library automatically through
          # pkg-config; vendored cross-target builds use Zig from this shell.
          buildInputs = [ghosttyLib];
          packages = [
            devToolchain
            zigPkg
            pkgs.nodejs
            pkgs.clang
            pkgs.libclang
            pkgs.pkg-config
            pkgs.openssl
            pkgs.cmake
            pkgs.ninja
          ] ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
            pkgs.libx11
            pkgs.libxcursor
            pkgs.libxrandr
            pkgs.libxinerama
            pkgs.libxi
            pkgs.libGL
            pkgs.libxkbcommon
            pkgs.wayland
          ];

          shellHook = ''
            export LIBCLANG_PATH=${pkgs.libclang.lib}/lib
          '' + pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
            # Unset Nix Darwin SDK env vars and remove the xcbuild
            # xcrun wrapper so Zig's SDK detection uses the real
            # system xcrun/xcode-select.
            unset SDKROOT
            unset DEVELOPER_DIR
            export PATH=$(echo "$PATH" | tr ':' '\n' | grep -v xcbuild | tr '\n' ':')
          '' + pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            # Make Ghostling able to find libGL on Linux.
            export LD_LIBRARY_PATH="$LD_LIBRARY_PATH:${pkgs.lib.makeLibraryPath [
              pkgs.libglvnd
              pkgs.wayland
              pkgs.libx11
              pkgs.libxkbcommon
              pkgs.libxi
            ]}"
          '';
        };

        # Rust ships no wasm64 std; reuse the nightly toolchain with rust-src
        # to build it with -Zbuild-std, without changing the native MSRV.
        devShells.wasm64 = pkgs.mkShell {
          packages = [nightlyToolchain zigPkg pkgs.nodejs];
        };
      }
    );
}
