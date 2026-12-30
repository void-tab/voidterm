//! `cargo xtask fetch-ghostty`: download, verify, and unpack the pinned release.

use std::{
    env,
    fmt::Write as _,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use crate::lock::{Artifact, Lock};

pub fn run(workspace: &Path) -> Result<()> {
    let lock = Lock::load(workspace)?;
    let cache = crate::cache_dir(workspace);

    ensure_zig(&lock, &cache)?;

    let downloads = lock.download_dir(&cache);
    let source = fetch(&lock.source, &downloads)?;
    let deps = fetch(&lock.deps, &downloads)?;

    let source_dir = lock.source_dir(&cache);
    unpack(&source, &source_dir, Some(&lock.version))?;
    let deps_dir = lock.deps_dir(&cache);
    unpack(&deps, &deps_dir, None)?;

    println!("libghostty-vt {} ready", lock.version);
    println!("  source: {}", source_dir.display());
    println!("  deps:   {}", deps_dir.display());
    Ok(())
}

/// Make sure a Zig of the pinned series is available; fetch the pinned tarball when it is not.
fn ensure_zig(lock: &Lock, cache: &Path) -> Result<()> {
    if let Some(zig) = env::var_os("ZIG") {
        println!("zig: using ZIG={}", Path::new(&zig).display());
        return Ok(());
    }
    if let Some(version) = zig_version(Path::new("zig")) {
        if version.starts_with(&format!("{}.", lock.zig.series)) {
            println!("zig: {version} on PATH");
            return Ok(());
        }
        println!(
            "zig: {version} on PATH is not {}x; fetching {}",
            lock.zig.series, lock.zig.version
        );
    }

    let dest = lock.zig_dir(cache);
    if dest.join("zig").is_file() {
        println!("zig: {} already fetched", dest.display());
        return Ok(());
    }

    let host = format!("{}-{}", env::consts::ARCH, env::consts::OS);
    let artifact = lock.zig.targets.get(&host).with_context(|| {
        format!(
            "vendor/ghostty.lock pins no Zig for {host}; install Zig {}x and set ZIG",
            lock.zig.series
        )
    })?;

    let toolchains = cache.join("toolchains");
    let tarball = fetch(artifact, &toolchains)?;
    let extracted = toolchains.join(tarball_stem(&tarball)?);
    if extracted.exists() {
        fs::remove_dir_all(&extracted)
            .with_context(|| format!("removing stale {}", extracted.display()))?;
    }
    extract(&tarball, &toolchains)?;
    fs::rename(&extracted, &dest)
        .with_context(|| format!("renaming {} to {}", extracted.display(), dest.display()))?;
    ensure!(
        dest.join("zig").is_file(),
        "{} has no zig binary",
        dest.display()
    );
    println!("zig: fetched {}", dest.display());
    Ok(())
}

/// Download `artifact` into `dir` unless it is already there; always verify its digest.
fn fetch(artifact: &Artifact, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = artifact
        .url
        .rsplit('/')
        .next()
        .context("artifact url has no file name")?;
    let dest = dir.join(name);

    if dest.is_file() {
        verify(&dest, &artifact.sha256)?;
        println!("verified {name}");
        return Ok(dest);
    }

    let partial = dir.join(format!("{name}.part"));
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "-o"])
        .arg(&partial)
        .arg(&artifact.url)
        .status()
        .context("running curl (needed to download the pinned artifacts)")?;
    ensure!(status.success(), "curl failed for {}", artifact.url);
    verify(&partial, &artifact.sha256)?;
    fs::rename(&partial, &dest).with_context(|| format!("renaming to {}", dest.display()))?;
    println!("downloaded {name}");
    Ok(dest)
}

fn verify(path: &Path, expected: &str) -> Result<()> {
    let actual = sha256(path)?;
    ensure!(
        actual == expected,
        "{}: sha256 {actual} does not match pinned {expected}; delete the file and re-run",
        path.display()
    );
    Ok(())
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 1 << 16];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

/// Unpack `tarball` so that its top-level directory lands at `dest`, unless it is already there.
/// `version`, when given, is checked against the unpacked `LIB_VERSION`.
fn unpack(tarball: &Path, dest: &Path, version: Option<&str>) -> Result<()> {
    if unpacked(dest, version) {
        println!("unpacked {}", dest.display());
        return Ok(());
    }
    if dest.exists() {
        fs::remove_dir_all(dest).with_context(|| format!("removing stale {}", dest.display()))?;
    }
    let parent = dest.parent().context("destination has no parent")?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    extract(tarball, parent)?;

    let top = parent.join(tarball_stem(tarball)?);
    if top != dest {
        fs::rename(&top, dest)
            .with_context(|| format!("renaming {} to {}", top.display(), dest.display()))?;
    }
    ensure!(
        unpacked(dest, version),
        "{} does not look like an unpacked {}",
        dest.display(),
        tarball.display()
    );
    println!("unpacked {}", dest.display());
    Ok(())
}

fn unpacked(dest: &Path, version: Option<&str>) -> bool {
    match version {
        Some(version) => {
            fs::read_to_string(dest.join("LIB_VERSION")).is_ok_and(|v| v.trim() == version)
        }
        None => fs::read_dir(dest).is_ok_and(|mut entries| entries.next().is_some()),
    }
}

fn extract(tarball: &Path, dir: &Path) -> Result<()> {
    let status = Command::new("tar")
        .arg("-xf")
        .arg(tarball)
        .arg("-C")
        .arg(dir)
        .status()
        .context("running tar (needed to unpack the pinned artifacts)")?;
    ensure!(status.success(), "tar failed for {}", tarball.display());
    Ok(())
}

/// Top-level directory a release tarball unpacks to: its file name without `.tar.gz` / `.tar.xz`.
fn tarball_stem(tarball: &Path) -> Result<String> {
    let name = tarball.file_name().unwrap_or_default().to_string_lossy();
    let name = name.strip_suffix(".part").unwrap_or(&name);
    for suffix in [".tar.gz", ".tar.xz", ".tgz", ".txz"] {
        if let Some(stem) = name.strip_suffix(suffix) {
            return Ok(stem.to_owned());
        }
    }
    bail!("{}: unsupported archive format", tarball.display())
}

fn zig_version(zig: &Path) -> Option<String> {
    let out = Command::new(zig).arg("version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
