//! Builds and links the pinned libghostty-vt static library.
//!
//! Library resolution, in order:
//!
//! 1. `GHOSTTY_VT_LIB_DIR` — directory holding a prebuilt `libghostty-vt.a`; no Zig needed.
//! 2. `GHOSTTY_SOURCE_DIR` — unpacked libghostty-vt source tree (offline checkout).
//! 3. `<cache>/ghostty/src/libghostty-vt-<version>` — what `cargo xtask fetch-ghostty` unpacks.
//!
//! `<cache>` is `$VOIDTERM_CACHE_DIR`, or `<workspace>/.cache`.
//!
//! Zig is `$ZIG`, else `zig` from `PATH`, else `<cache>/toolchains/zig-<version>/zig`.
//! The build is cached: Zig's caches live under `<cache>/ghostty/zig-*` and the install
//! prefix under `<cache>/ghostty/build/`, so later builds only re-check the build graph.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Deserialize;

#[derive(Deserialize)]
struct Lock {
    version: String,
    optimize: String,
    cpu: String,
    source: Artifact,
    zig: Zig,
}

#[derive(Deserialize)]
struct Artifact {
    sha256: String,
}

#[derive(Deserialize)]
struct Zig {
    version: String,
    series: String,
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let workspace = manifest
        .parent()
        .and_then(Path::parent)
        .expect("vtsys: workspace root")
        .to_path_buf();
    let lock_path = workspace.join("vendor/ghostty.lock");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    for var in [
        "GHOSTTY_VT_LIB_DIR",
        "GHOSTTY_SOURCE_DIR",
        "GHOSTTY_DEPS_DIR",
        "VOIDTERM_CACHE_DIR",
        "ZIG",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    let target = env::var("TARGET").expect("TARGET");
    let host = env::var("HOST").expect("HOST");
    assert_eq!(
        target, host,
        "vtsys: cross-compiling libghostty-vt is not supported yet (target {target}, host {host})"
    );

    let lock: Lock = toml::from_str(
        &fs::read_to_string(&lock_path)
            .unwrap_or_else(|e| panic!("vtsys: read {}: {e}", lock_path.display())),
    )
    .unwrap_or_else(|e| panic!("vtsys: parse {}: {e}", lock_path.display()));

    let (lib_dir, zig_version) = match env::var_os("GHOSTTY_VT_LIB_DIR") {
        Some(dir) => (PathBuf::from(dir), "n/a (prebuilt)".to_owned()),
        None => build_with_zig(&workspace, &lock),
    };
    let archive = lib_dir.join("libghostty-vt.a");
    assert!(archive.is_file(), "vtsys: {} not found", archive.display());

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
    println!("cargo:rustc-env=VOIDTERM_GHOSTTY_VERSION={}", lock.version);
    println!(
        "cargo:rustc-env=VOIDTERM_GHOSTTY_SOURCE_SHA256={}",
        lock.source.sha256
    );
    println!("cargo:rustc-env=VOIDTERM_ZIG_VERSION={zig_version}");
}

fn build_with_zig(workspace: &Path, lock: &Lock) -> (PathBuf, String) {
    let cache = cache_dir(workspace);
    let source = match env::var_os("GHOSTTY_SOURCE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => cache
            .join("ghostty/src")
            .join(format!("libghostty-vt-{}", lock.version)),
    };
    assert!(
        source.join("build.zig").is_file(),
        "vtsys: libghostty-vt source not found at {}; run `cargo xtask fetch-ghostty` or set GHOSTTY_SOURCE_DIR",
        source.display()
    );

    let zig = find_zig(&cache, lock);
    let zig_version =
        zig_version(&zig).unwrap_or_else(|| panic!("vtsys: cannot run {}", zig.display()));

    let prefix = cache.join("ghostty/build").join(format!(
        "libghostty-vt-{}-{}-{}",
        lock.version, lock.optimize, lock.cpu
    ));
    fs::create_dir_all(&prefix)
        .unwrap_or_else(|e| panic!("vtsys: create {}: {e}", prefix.display()));

    let mut build = Command::new(&zig);
    build
        .arg("build")
        .arg("--prefix")
        .arg(&prefix)
        .arg("--cache-dir")
        .arg(cache.join("ghostty/zig-local"))
        .arg(format!("-Doptimize={}", lock.optimize))
        .arg(format!("-Dcpu={}", lock.cpu))
        .env("ZIG_GLOBAL_CACHE_DIR", cache.join("ghostty/zig-global"))
        .current_dir(&source);

    // The dependency tarball makes the build offline; without it Zig fetches packages itself.
    let deps = env::var_os("GHOSTTY_DEPS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            cache
                .join("ghostty/deps")
                .join(format!("libghostty-vt-{}-deps", lock.version))
        });
    if deps.is_dir() {
        build.arg("--system").arg(&deps);
    }

    let status = build
        .status()
        .unwrap_or_else(|e| panic!("vtsys: run {}: {e}", zig.display()));
    assert!(
        status.success(),
        "vtsys: `zig build` failed for libghostty-vt {}",
        lock.version
    );

    (prefix.join("lib"), zig_version)
}

fn find_zig(cache: &Path, lock: &Lock) -> PathBuf {
    if let Some(zig) = env::var_os("ZIG") {
        return PathBuf::from(zig);
    }

    let series = format!("{}.", lock.zig.series);
    if let Some(version) = zig_version(Path::new("zig")) {
        assert!(
            version.starts_with(&series),
            "vtsys: zig {version} on PATH is not Zig {}x; libghostty-vt {} needs it (set ZIG or run `cargo xtask fetch-ghostty`)",
            lock.zig.series,
            lock.version
        );
        return PathBuf::from("zig");
    }

    let fetched = cache
        .join("toolchains")
        .join(format!("zig-{}", lock.zig.version))
        .join("zig");
    assert!(
        fetched.is_file(),
        "vtsys: no Zig {}x found; run `cargo xtask fetch-ghostty`, put zig on PATH, or set ZIG",
        lock.zig.series
    );
    fetched
}

fn zig_version(zig: &Path) -> Option<String> {
    let out = Command::new(zig).arg("version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn cache_dir(workspace: &Path) -> PathBuf {
    env::var_os("VOIDTERM_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join(".cache"))
}
