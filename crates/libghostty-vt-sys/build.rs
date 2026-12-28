use std::env;
use std::path::{Path, PathBuf};

// Keep the release version and checksums in sync with the bindings and Nix pin.
// The commit records which source revision this release corresponds to.
// Kept at top level because flake.nix's bindings-fresh check matches these
// lines verbatim.
#[cfg(feature = "vendored")]
const GHOSTTY_COMMIT: &str = "58deb5fb92503433c9da25047f9e7932b0ef1a2c";
#[cfg(feature = "vendored")]
const GHOSTTY_VERSION: &str = "1.1.0";

/// File name of the static archive on Windows. Ghostty installs it under this
/// name for every Windows ABI so it does not collide with `ghostty-vt.lib`,
/// the import library for `ghostty-vt.dll`. Validation and link emission must
/// agree on it, or the build silently links the import library instead.
const WINDOWS_STATIC_LIB_FILE: &str = "ghostty-vt-static.lib";

#[derive(Clone, Copy)]
enum LinkMode {
    Dynamic,
    Static,
}

impl LinkMode {
    fn current() -> Self {
        if cfg!(feature = "link-dynamic") {
            Self::Dynamic
        } else {
            Self::Static
        }
    }

    fn pkg_config_name(self) -> &'static str {
        match self {
            Self::Dynamic => "libghostty-vt",
            Self::Static => "libghostty-vt-static",
        }
    }
}

fn main() {
    // docs.rs has no Zig toolchain. The checked-in bindings in src/bindings.rs
    // are enough for generating documentation, so skip the entire native
    // build when running under docs.rs.
    if env::var("DOCS_RS").is_ok() {
        return;
    }

    // Miri cannot load or call the native Ghostty library. The Miri suite stays
    // within Rust-owned seams, so there is nothing to build or link for it.
    if env::var("CARGO_CFG_MIRI").is_ok() {
        return;
    }

    let link_mode = LinkMode::current();
    // Cargo always sets TARGET for build scripts, so read it once here and
    // hand it to whichever path runs rather than re-reading it per call site.
    let target = env::var("TARGET").expect("TARGET must be set");

    // Wasm consumers link the archive into their own module, not a native
    // shared library. Check before pkg-config as well as the source build.
    assert!(
        !target.starts_with("wasm") || matches!(link_mode, LinkMode::Static),
        "Wasm targets support static linking only; disable the link-dynamic feature"
    );

    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_SYS_CPU");
    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_SYS_OPTIMIZE");
    println!("cargo:rerun-if-env-changed=GHOSTTY_SOURCE_DIR");
    println!("cargo:rerun-if-env-changed=GHOSTTY_DIR");
    println!("cargo:rerun-if-env-changed=GHOSTTY_LIB_DIR");
    println!("cargo:rerun-if-env-changed=GHOSTTY_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=GHOSTTY_ZIG_SYSTEM_DIR");
    println!("cargo:rerun-if-env-changed=ZIG");
    println!("cargo:rerun-if-changed=build.rs");

    if cfg!(feature = "vendored") {
        assert!(
            matches!(link_mode, LinkMode::Static),
            "vendored and link-dynamic are mutually exclusive; vendored builds a static library"
        );
        #[cfg(feature = "vendored")]
        vendored::build(&target);
    } else {
        // gen-bindings legitimately reads headers from GHOSTTY_SOURCE_DIR
        // without vendored; warn everywhere else so a local checkout override
        // is not silently ignored in favor of the system library.
        if !cfg!(feature = "bindgen-tool") && env::var_os("GHOSTTY_SOURCE_DIR").is_some() {
            println!(
                "cargo:warning=GHOSTTY_SOURCE_DIR is ignored without the `vendored` feature; \
                 enable `vendored` to build from local sources"
            );
        }

        // Explicit paths support installations without pkg-config, including
        // Windows and split library/header outputs from package managers.
        let prefix = env::var_os("GHOSTTY_DIR").map(PathBuf::from);
        let lib_dir = env::var_os("GHOSTTY_LIB_DIR")
            .map(PathBuf::from)
            .or_else(|| prefix.as_ref().map(|dir| dir.join("lib")));
        let include_dir = env::var_os("GHOSTTY_INCLUDE_DIR")
            .map(PathBuf::from)
            .or_else(|| prefix.as_ref().map(|dir| dir.join("include")));
        match (lib_dir, include_dir) {
            (Some(lib_dir), Some(include_dir)) => {
                link_install(link_mode, &target, &lib_dir, &include_dir);
            }
            (None, None) => link_pkg_config(link_mode, &target),
            _ => panic!(
                "set GHOSTTY_DIR, or both GHOSTTY_LIB_DIR and GHOSTTY_INCLUDE_DIR, \
                 to use an installed library"
            ),
        }
    }
}

/// Validate and link either a source build or an explicitly supplied library.
fn link_install(link_mode: LinkMode, target: &str, lib_dir: &Path, include_dir: &Path) {
    assert!(
        lib_dir.is_dir(),
        "expected library directory at {}",
        lib_dir.display()
    );
    assert!(
        include_dir.join("ghostty").join("vt.h").exists(),
        "expected header at {}",
        include_dir.join("ghostty").join("vt.h").display()
    );

    match link_mode {
        LinkMode::Dynamic => {
            println!("cargo:rustc-link-search=native={}", lib_dir.display());
            println!("cargo:rustc-link-lib=dylib=ghostty-vt");
        }
        LinkMode::Static => {
            let search_dir = static_search_dir(target, lib_dir);
            println!("cargo:rustc-link-search=native={}", search_dir.display());
            emit_static_link_lib(target);
        }
    }
    // The generator must use headers from this install, not stale outputs
    // left behind by a previous release or a different feature set.
    println!(
        "cargo:rustc-env=LIBGHOSTTY_VT_SYS_INCLUDE_DIR={}",
        include_dir.display()
    );
    emit_include_metadata(&[include_dir.to_owned()]);
}

/// A search directory holding only the static archive from `lib_dir`.
///
/// Installs put the shared library next to the archive, and
/// Apple's linker resolves `-lghostty-vt` to the dylib when both are on the
/// search path, which leaves test binaries needing it at run time. Copying
/// the archive alone into OUT_DIR makes the static link unambiguous.
fn static_search_dir(target: &str, lib_dir: &Path) -> PathBuf {
    let file = if target.contains("windows") {
        WINDOWS_STATIC_LIB_FILE
    } else {
        "libghostty-vt.a"
    };
    let archive = lib_dir.join(file);
    assert!(
        archive.is_file(),
        "expected static library at {}",
        archive.display()
    );
    println!("cargo:rerun-if-changed={}", archive.display());
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let search_dir = out_dir.join("ghostty-static");
    std::fs::create_dir_all(&search_dir)
        .unwrap_or_else(|error| panic!("failed to create {}: {error}", search_dir.display()));
    std::fs::copy(&archive, search_dir.join(file))
        .unwrap_or_else(|error| panic!("failed to copy {}: {error}", archive.display()));
    search_dir
}

/// Emit the link directive for the static archive.
///
/// Zig names static archives `<name>.lib` on every Windows ABI, so neither
/// name rustc derives from a plain `static=ghostty-vt` finds the archive
/// there: MSVC resolves it to `ghostty-vt.lib`, the DLL import library, which
/// links but leaves a load-time dependency on `ghostty-vt.dll`; the GNU
/// targets look for `libghostty-vt.a`, which no Windows build produces, and
/// fail outright. Link the exact file name Ghostty installs instead, which
/// `+verbatim` passes through to rustc's archive lookup untouched.
fn emit_static_link_lib(target: &str) {
    if target.contains("windows") {
        println!("cargo:rustc-link-lib=static:+verbatim={WINDOWS_STATIC_LIB_FILE}");
        println!("cargo:rustc-link-lib=ntdll");
    } else {
        println!("cargo:rustc-link-lib=static=ghostty-vt");
    }
}

fn link_pkg_config(link_mode: LinkMode, target: &str) {
    let mut config = pkg_config::Config::new();
    let lib = match link_mode {
        LinkMode::Dynamic => config.statik(false).probe(link_mode.pkg_config_name()),
        LinkMode::Static => config
            .statik(true)
            .cargo_metadata(false)
            .probe(link_mode.pkg_config_name()),
    };
    let lib = lib.unwrap_or_else(|error| {
        panic!(
            "could not find an installed libghostty-vt: {error}\n\
             Install the library and pkg-config, set GHOSTTY_DIR (or GHOSTTY_LIB_DIR and \
             GHOSTTY_INCLUDE_DIR), or enable vendored to build from source with Zig"
        )
    });

    match link_mode {
        // pkg-config emits an unqualified link directive. Specify the kind
        // explicitly so rustc records Ghostty as a dynamic dependency.
        LinkMode::Dynamic => println!("cargo:rustc-link-lib=dylib=ghostty-vt"),
        LinkMode::Static => emit_static_pkg_config_metadata(&lib, target),
    }
    if let Some(include_dir) = lib.include_paths.first() {
        println!(
            "cargo:rustc-env=LIBGHOSTTY_VT_SYS_INCLUDE_DIR={}",
            include_dir.display()
        );
    }
    emit_include_metadata(&lib.include_paths);
}

fn emit_static_pkg_config_metadata(lib: &pkg_config::Library, target: &str) {
    for path in &lib.link_paths {
        println!("cargo:rustc-link-search=native={}", path.display());
    }
    for path in &lib.link_files {
        if let Some(parent) = path.parent() {
            println!("cargo:rustc-link-search=native={}", parent.display());
        }
    }
    for path in &lib.framework_paths {
        println!("cargo:rustc-link-search=framework={}", path.display());
    }
    for framework in &lib.frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }

    emit_static_link_lib(target);
    for library in &lib.libs {
        if library != "ghostty-vt" {
            println!("cargo:rustc-link-lib={library}");
        }
    }
    for args in &lib.ld_args {
        if !args.is_empty() {
            println!("cargo:rustc-link-arg=-Wl,{}", args.join(","));
        }
    }
}

fn emit_include_metadata(include_paths: &[PathBuf]) {
    if include_paths.is_empty() {
        return;
    }

    let joined = env::join_paths(include_paths)
        .unwrap_or_else(|error| panic!("failed to join include paths for cargo metadata: {error}"));
    println!("cargo:include={}", joined.to_string_lossy());
}

#[cfg(feature = "vendored")]
mod vendored {
    use std::env;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use sha2::{Digest, Sha256};

    use super::{GHOSTTY_COMMIT, GHOSTTY_VERSION, LinkMode, link_install};

    const GHOSTTY_TARBALL_SHA256: &str =
        "e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570";

    /// Build libghostty-vt from source via zig. The zig build itself generates
    /// shared and static artifacts plus pkg-config files in `share/pkgconfig/`.
    pub(super) fn build(target: &str) {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
        let host = env::var("HOST").expect("HOST must be set");

        // Locate ghostty source: env override > fetch into OUT_DIR.
        let ghostty_dir = match env::var("GHOSTTY_SOURCE_DIR") {
            Ok(dir) => {
                let p = PathBuf::from(dir);
                assert!(
                    p.join("build.zig").exists(),
                    "GHOSTTY_SOURCE_DIR does not contain build.zig: {}",
                    p.display()
                );
                p
            }
            Err(_) => fetch_ghostty(&out_dir),
        };

        // Build libghostty-vt via zig.
        let install_prefix = out_dir.join("ghostty-install");
        // Upstream installs the Wasm archive and standalone module, but not
        // headers. Use the same source revision rather than a host installation.
        let include_dir = if target.starts_with("wasm") {
            ghostty_dir.join("include")
        } else {
            install_prefix.join("include")
        };
        let zig_cache_dir = out_dir.join("zig-cache");
        let zig_global_cache_dir = out_dir.join("zig-global-cache");

        let optimize = zig_optimize_mode();
        let cpu = env::var("LIBGHOSTTY_VT_SYS_CPU").unwrap_or_else(|_| "baseline".to_owned());
        assert!(
            !cpu.is_empty(),
            "LIBGHOSTTY_VT_SYS_CPU must not be empty when set"
        );

        // iOS builds go through ghostty's emit-xcframework path instead of a flat
        // `-Dtarget=<ios> --sysroot=<sdk>` invocation. The flat build breaks down
        // for iOS: a generic target baseline can't compile simdutf's always_inline
        // NEON intrinsics, and `--sysroot` applies globally so it leaks into the
        // native codegen tools ghostty runs mid-build. The xcframework path runs
        // host-native and configures each Apple platform itself, so we build that
        // and pull out the library we need afterwards.
        let ios_platform = ios_xcframework_platform(target);
        if ios_platform.is_some() {
            // Ghostty only emits the xcframework when zig itself runs on macOS
            // (it shells out to xcodebuild). Without this check a Linux cross
            // build would silently produce a host-native library and then fail on
            // a confusing missing-xcframework assertion after the full build.
            assert!(
                host.contains("apple-darwin"),
                "building for {target} requires a macOS host with Xcode and the iOS SDK \
                 (ghostty's emit-xcframework path runs host-native); host is {host}"
            );
        }

        // Users can override the zig command with the `ZIG` env variable.
        // We default to assuming zig is in path.
        let zig = env::var_os("ZIG").unwrap_or_else(|| "zig".into());
        let mut build = Command::new(zig);
        build
            .arg("build")
            .arg("-Demit-lib-vt=true")
            .arg(format!("-Doptimize={optimize}"))
            // Cargo artifacts may run on older CPUs than the build host. Without
            // an explicit CPU model, Zig may emit host-specific instructions that
            // make distributed binaries fail with an illegal instruction. Users
            // building for a known machine can explicitly request `native` or a
            // named Zig CPU model through LIBGHOSTTY_VT_SYS_CPU.
            //
            // For iOS builds this only affects the host-native flat artifacts:
            // ghostty resolves its own per-platform targets for the xcframework
            // slices, so -Dcpu does not leak into them.
            .arg(format!("-Dcpu={cpu}"))
            .arg(if ios_platform.is_some() {
                "-Demit-xcframework=true"
            } else {
                "-Demit-xcframework=false"
            })
            .arg("-Dapp-runtime=none")
            .arg("--prefix")
            .arg(&install_prefix)
            .arg("--cache-dir")
            .arg(&zig_cache_dir)
            .current_dir(&ghostty_dir);

        // Package managers can provide Ghostty's Zig package cache ahead of time
        // and ask Zig to resolve packages from that immutable store path instead
        // of fetching during this Cargo build script. Those sandboxes usually
        // have no writable home either, so the global cache goes under OUT_DIR.
        // Zig 0.17 removed `--global-cache-dir`; the global cache can only be
        // redirected through the environment now (as ghostty's own
        // nix/build-support/update-mirror.nu does).
        if let Ok(dir) = env::var("GHOSTTY_ZIG_SYSTEM_DIR") {
            assert!(
                !dir.is_empty(),
                "GHOSTTY_ZIG_SYSTEM_DIR must not be empty when set"
            );
            let zig_system_dir = PathBuf::from(dir);
            assert!(
                zig_system_dir.exists(),
                "GHOSTTY_ZIG_SYSTEM_DIR does not exist: {}",
                zig_system_dir.display()
            );
            build
                .arg("--system")
                .arg(&zig_system_dir)
                .env("ZIG_GLOBAL_CACHE_DIR", &zig_global_cache_dir);
        }

        // Pass -Dtarget only for non-iOS cross targets; native builds let zig
        // auto-detect the host. iOS builds run host-native inside the xcframework
        // emit, so they must not pass -Dtarget or a global --sysroot.
        if target != host && ios_platform.is_none() {
            let zig_target = zig_target(target);
            build.arg(format!("-Dtarget={zig_target}"));
        }

        let status = build
            .status()
            .unwrap_or_else(|error| panic!("failed to execute zig build: {error}"));
        assert!(status.success(), "zig build failed with status {status}");

        // The emit also installs host-native flat artifacts; replace them with the
        // iOS library so the link emission below picks up the right arch.
        if let Some(platform) = ios_platform {
            extract_xcframework_lib(&install_prefix, platform);
        }

        let lib_dir = install_prefix.join("lib");
        link_install(LinkMode::Static, target, &lib_dir, &include_dir);
    }

    /// Decide which Zig `OptimizeMode` to pass to `zig build`.
    ///
    /// The `LIBGHOSTTY_VT_SYS_OPTIMIZE` environment variable overrides this unconditionally; accepted
    /// values are the four Zig `OptimizeMode` names (`Debug`, `ReleaseSafe`, `ReleaseFast`,
    /// `ReleaseSmall`).
    ///
    /// Defaults to `ReleaseFast` for optimized builds. If `DEBUG` is `true` (as cargo sets for the
    /// `dev` profile), `Debug` mode is used. Otherwise, if `OPT_LEVEL` is `s` or `z`, `ReleaseSmall`
    /// is used.
    fn zig_optimize_mode() -> &'static str {
        if let Ok(override_mode) = env::var("LIBGHOSTTY_VT_SYS_OPTIMIZE") {
            return match override_mode.as_str() {
                "Debug" => "Debug",
                "ReleaseSafe" => "ReleaseSafe",
                "ReleaseFast" => "ReleaseFast",
                "ReleaseSmall" => "ReleaseSmall",
                other => panic!(
                    "LIBGHOSTTY_VT_SYS_OPTIMIZE must be one of Debug, ReleaseSafe, ReleaseFast, ReleaseSmall (got '{other}')"
                ),
            };
        }

        if env::var("DEBUG").as_deref() == Ok("true") {
            return "Debug";
        }

        match env::var("OPT_LEVEL").as_deref() {
            Ok("s") | Ok("z") => "ReleaseSmall",
            _ => "ReleaseFast",
        }
    }

    /// Cache a verified, completely extracted source release under Cargo's OUT_DIR.
    /// Use the release's source distribution, not GitHub's generated tag archive:
    /// only the former includes LIB_VERSION and the packaged library sources.
    /// A failed download or extraction never writes the completion stamp, and
    /// network failures never silently switch to a different library or source.
    fn fetch_ghostty(out_dir: &Path) -> PathBuf {
        eprintln!("Using Ghostty {GHOSTTY_VERSION} (source revision {GHOSTTY_COMMIT})");
        let name = format!("libghostty-vt-{GHOSTTY_VERSION}.tar.gz");
        // Keep the unpacked directory name short rather than using the 64-char
        // SHA-256: Cargo's OUT_DIR on Windows is already deep, and a long parent
        // pushes Zig's `zig-pkg/uucode-...` working directory past MAX_PATH.
        let unpacked = out_dir.join("src");
        let stamp = unpacked.join(".complete");
        if std::fs::read_to_string(&stamp).ok().as_deref() == Some(GHOSTTY_TARBALL_SHA256) {
            return unpacked.join(format!("libghostty-vt-{GHOSTTY_VERSION}"));
        }

        let archive = out_dir.join(&name);
        let partial = out_dir.join(format!("{name}.part"));
        if !archive.exists() {
            let url =
                format!("https://release.files.ghostty.org/libghostty-vt/{GHOSTTY_VERSION}/{name}");
            eprintln!("Downloading {url}");
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_secs(120)))
                .build()
                .into();
            let mut response = agent.get(&url).call().expect("download Ghostty release");
            let mut file = std::fs::File::create(&partial).expect("create release download");
            std::io::copy(&mut response.body_mut().as_reader(), &mut file)
                .expect("read release download");
        }

        let downloaded = if archive.exists() { &archive } else { &partial };
        let mut file = std::fs::File::open(downloaded).expect("open release download");
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).expect("hash release download");
        drop(file);
        let actual = format!("{:x}", hash.finalize());
        if actual != GHOSTTY_TARBALL_SHA256 {
            std::fs::remove_file(downloaded).expect("remove invalid release download");
            panic!("SHA-256 mismatch for {name}: expected {GHOSTTY_TARBALL_SHA256}, got {actual}");
        }
        if downloaded == &partial {
            std::fs::rename(&partial, &archive).expect("cache verified release download");
        }
        if unpacked.exists() {
            std::fs::remove_dir_all(&unpacked).expect("remove incomplete release extraction");
        }
        let file = std::fs::File::open(&archive).expect("open verified release archive");
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(&unpacked)
            .expect("extract release tarball");
        std::fs::write(stamp, GHOSTTY_TARBALL_SHA256).expect("mark release extraction complete");
        unpacked.join(format!("libghostty-vt-{GHOSTTY_VERSION}"))
    }

    /// The platform directory inside `ghostty-vt.xcframework` for an iOS Rust
    /// target, or `None` for targets that build directly via `-Dtarget`. Ghostty
    /// emits an arm64-only simulator library (what the simulator runs on Apple
    /// silicon), so x86_64-apple-ios is not supported here.
    fn ios_xcframework_platform(target: &str) -> Option<&'static str> {
        match target {
            "aarch64-apple-ios" => Some("ios-arm64"),
            "aarch64-apple-ios-sim" => Some("ios-arm64-simulator"),
            _ => None,
        }
    }

    /// Copy an xcframework platform's static lib + headers into the flat
    /// `<prefix>/lib/libghostty-vt.a` and `<prefix>/include` layout the link
    /// emission expects, replacing the host-native artifacts the emit installed.
    fn extract_xcframework_lib(install_prefix: &Path, platform: &str) {
        let platform_dir = install_prefix
            .join("lib")
            .join("ghostty-vt.xcframework")
            .join(platform);
        // Ghostty emits iOS xcframework slices only when it detects the iOS SDK,
        // silently skipping them otherwise, so a missing directory here almost
        // always means the SDK is absent rather than a build failure.
        assert!(
            platform_dir.is_dir(),
            "expected xcframework platform dir {platform} at {}; \
             ghostty emits iOS slices only when the iOS SDK is detected, \
             so install it via Xcode (Settings > Components)",
            platform_dir.display()
        );
        // ghostty names the Apple static libraries `libghostty-vt-fat.a`.
        let src_lib = platform_dir.join("libghostty-vt-fat.a");
        assert!(
            src_lib.exists(),
            "expected static lib at {}",
            src_lib.display()
        );

        let lib_dir = install_prefix.join("lib");
        let dest_lib = lib_dir.join("libghostty-vt.a");
        std::fs::copy(&src_lib, &dest_lib).unwrap_or_else(|error| {
            panic!(
                "failed to copy {} -> {}: {error}",
                src_lib.display(),
                dest_lib.display()
            )
        });

        // Headers are arch-independent, but prefer the platform's own copy.
        let headers = platform_dir.join("Headers");
        if headers.is_dir() {
            copy_dir_all(&headers, &install_prefix.join("include"));
        }
    }

    /// Recursively copy a directory tree (merging into `dst` if it exists).
    fn copy_dir_all(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst)
            .unwrap_or_else(|error| panic!("failed to create {}: {error}", dst.display()));
        let entries = std::fs::read_dir(src)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", src.display()));
        for entry in entries {
            let entry = entry.unwrap_or_else(|error| {
                panic!("failed to read entry in {}: {error}", src.display())
            });
            let from = entry.path();
            let to = dst.join(entry.file_name());
            let file_type = entry
                .file_type()
                .unwrap_or_else(|error| panic!("failed to stat {}: {error}", from.display()));
            if file_type.is_dir() {
                copy_dir_all(&from, &to);
            } else {
                std::fs::copy(&from, &to)
                    .unwrap_or_else(|error| panic!("failed to copy {}: {error}", from.display()));
            }
        }
    }

    fn zig_target(target: &str) -> &'static str {
        match target {
            "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
            "x86_64-unknown-linux-musl" => "x86_64-linux-musl",
            "aarch64-unknown-linux-gnu" => "aarch64-linux-gnu",
            "aarch64-unknown-linux-musl" => "aarch64-linux-musl",
            "aarch64-apple-darwin" => "aarch64-macos-none",
            "x86_64-apple-darwin" => "x86_64-macos-none",
            "x86_64-pc-windows-gnu" => "x86_64-windows-gnu",
            "aarch64-pc-windows-gnullvm" => "aarch64-windows-gnu",
            "x86_64-pc-windows-msvc" => "x86_64-windows-msvc",
            "aarch64-pc-windows-msvc" => "aarch64-windows-msvc",
            "aarch64-linux-android" => "aarch64-linux-android",
            "x86_64-linux-android" => "x86_64-linux-android",
            "wasm32-unknown-unknown" => "wasm32-freestanding",
            "wasm64-unknown-unknown" => "wasm64-freestanding",
            other => panic!("unsupported Rust target for vendored build: {other}"),
        }
    }
}
