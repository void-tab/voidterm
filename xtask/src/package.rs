//! `cargo xtask package-rpm`, `package-deb`, and `package-appimage`: build (or take)
//! the release binary, stage the desktop pieces and docs beside it, and assemble the
//! package.
//!
//! The RPM and DEB builds take a prebuilt binary on purpose: the workspace builds
//! libghostty-vt with a pinned Zig toolchain and fetches crates from the registry,
//! which package build roots do not have. The RPM spec installs the prebuilt payload
//! and leaves RPM's dependency generator to record the linked libraries. The DEB
//! control file records the runtime dependencies directly. The AppImage wraps the
//! staged AppDir with `appimagetool`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};

use crate::icons;

/// The release profile binary name.
const BINARY: &str = "voidterm";

/// The license files the bundled binary must carry.
const LICENSES: [&str; 6] = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "crates/ui/assets/fonts/PlusJakartaSans-OFL.txt",
    "crates/ui/assets/fonts/JetBrainsMonoNerdFontMono-OFL.txt",
    "crates/ui/assets/fonts/NerdFonts-LICENSE",
    "crates/ui/assets/fonts/AdwaitaMono-LICENSE",
];

/// Build the RPM; `binary` overrides the release binary when packaging a prebuilt build.
pub fn run_rpm(workspace: &Path, binary: Option<&Path>) -> Result<()> {
    let version = workspace_version(workspace)?;
    let binary = release_binary(workspace, binary)?;

    let package_dir = target_dir(workspace).join("package");
    let topdir = package_dir.join("rpm");
    if topdir.exists() {
        fs::remove_dir_all(&topdir).with_context(|| format!("clear {}", topdir.display()))?;
    }
    for directory in ["BUILD", "BUILDROOT", "RPMS", "SOURCES", "SPECS", "SRPMS"] {
        fs::create_dir_all(topdir.join(directory))
            .with_context(|| format!("create {}/{directory}", topdir.display()))?;
    }

    let sources = topdir.join("SOURCES");
    copy(&binary, &sources.join(BINARY))?;
    copy(
        &workspace.join("packaging/voidterm.desktop"),
        &sources.join("voidterm.desktop"),
    )?;
    copy(
        &workspace.join("assets/logo.svg"),
        &sources.join("voidterm.svg"),
    )?;
    let logo =
        fs::read_to_string(workspace.join("assets/logo.svg")).context("read assets/logo.svg")?;
    icons::stage(&logo, &sources.join("icons"))?;
    copy(&workspace.join("README.md"), &sources.join("README.md"))?;
    for license in LICENSES {
        let name = Path::new(license)
            .file_name()
            .expect("license path has a file name");
        copy(&workspace.join(license), &sources.join(name))?;
    }
    let spec = topdir.join("SPECS/voidterm.spec");
    copy(&workspace.join("packaging/rpm/voidterm.spec"), &spec)?;

    let status = Command::new("rpmbuild")
        .arg("-bb")
        .arg(&spec)
        .arg("--define")
        .arg(format!("_topdir {}", topdir.display()))
        .arg("--define")
        .arg(format!("voidterm_version {version}"))
        .current_dir(workspace)
        .status()
        .context("run rpmbuild (install the rpm-build package)")?;
    if !status.success() {
        bail!("rpmbuild exited with {status}");
    }

    let rpms = built_rpms(&topdir.join("RPMS"))?;
    let [rpm] = rpms.as_slice() else {
        bail!("expected one RPM in RPMS, found {}", rpms.len());
    };
    let destination = package_dir.join(rpm.file_name().expect("the built RPM is a file"));
    fs::copy(rpm, &destination)
        .with_context(|| format!("copy RPM to {}", destination.display()))?;
    fs::remove_dir_all(&topdir).with_context(|| format!("clean {}", topdir.display()))?;
    println!("{}", destination.display());
    Ok(())
}

/// Build the Debian package; `binary` overrides the release binary when packaging a
/// prebuilt build.
pub fn run_deb(workspace: &Path, binary: Option<&Path>) -> Result<()> {
    let version = workspace_version(workspace)?;
    let binary = release_binary(workspace, binary)?;
    let arch = deb_arch()?;
    let package_dir = target_dir(workspace).join("package");
    let staging_dir = package_dir.join("deb");
    let root = staging_dir.join(format!("voidterm_{version}_{arch}"));
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)
            .with_context(|| format!("clear {}", staging_dir.display()))?;
    }

    stage_usr(workspace, &binary, &root)?;
    copy(
        &workspace.join("packaging/debian/copyright"),
        &root.join("usr/share/doc/voidterm/copyright"),
    )?;

    let installed_size = directory_size(&root)?.div_ceil(1024);
    let debian = root.join("DEBIAN");
    fs::create_dir_all(&debian).with_context(|| format!("create {}", debian.display()))?;
    let description = "voidterm is a GPU terminal emulator with WYSIWYG Markdown notes, workspace layouts, SSH remotes, and an external-process plugin host.";
    let control = format!(
        concat!(
            "Package: voidterm\n",
            "Version: {version}\n",
            "Architecture: {arch}\n",
            "Maintainer: voidterm Maintainers\n",
            "Section: x11\n",
            "Priority: optional\n",
            "Installed-Size: {installed_size}\n",
            "Depends: libc6 (>= 2.35), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, hicolor-icon-theme, libvulkan1, libwayland-client0, libwayland-egl1, libegl1, ncurses-base\n",
            "Recommends: xdg-utils, libnotify-bin, openssh-client, ffmpeg\n",
            "Description: GPU terminal emulator with Markdown notes and plugins\n",
            " {description}\n",
        ),
        version = version,
        arch = arch,
        installed_size = installed_size,
        description = description,
    );
    fs::write(debian.join("control"), control)
        .with_context(|| format!("write {}", debian.join("control").display()))?;
    normalize_modes(&root)?;

    let destination = package_dir.join(format!("voidterm_{version}_{arch}.deb"));
    if destination.exists() {
        fs::remove_file(&destination)
            .with_context(|| format!("remove {}", destination.display()))?;
    }
    let status = Command::new("dpkg-deb")
        .arg("--root-owner-group")
        .arg("-Zxz")
        .arg("--build")
        .arg(&root)
        .arg(&destination)
        .status()
        .context("run dpkg-deb (install the dpkg package)")?;
    if !status.success() {
        bail!("dpkg-deb exited with {status}");
    }
    fs::remove_dir_all(&staging_dir).with_context(|| format!("clean {}", staging_dir.display()))?;
    println!("{}", destination.display());
    Ok(())
}

/// Build the AppImage; `binary` overrides the release binary when packaging a prebuilt
/// build. Uses `$APPIMAGETOOL` or `appimagetool` on `PATH`.
pub fn run_appimage(workspace: &Path, binary: Option<&Path>) -> Result<()> {
    let version = workspace_version(workspace)?;
    let binary = release_binary(workspace, binary)?;
    let arch = appimage_arch()?;
    let package_dir = target_dir(workspace).join("package");
    let staging_dir = package_dir.join("appimage");
    let appdir = staging_dir.join("voidterm.AppDir");
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)
            .with_context(|| format!("clear {}", staging_dir.display()))?;
    }

    let icons = stage_usr(workspace, &binary, &appdir)?;
    let largest = icons
        .iter()
        .max_by_key(|icon| icon.pixels)
        .context("assets/logo.svg produced no icon sizes")?;
    copy(
        &appdir
            .join("usr/share/icons/hicolor")
            .join(&largest.directory)
            .join("apps/voidterm.png"),
        &appdir.join("voidterm.png"),
    )?;
    copy(
        &workspace.join("packaging/voidterm.desktop"),
        &appdir.join("voidterm.desktop"),
    )?;
    copy(&workspace.join("packaging/AppRun"), &appdir.join("AppRun"))?;
    normalize_modes(&appdir)?;

    let destination = package_dir.join(format!("voidterm-{version}-{arch}.AppImage"));
    if destination.exists() {
        fs::remove_file(&destination)
            .with_context(|| format!("remove {}", destination.display()))?;
    }
    let tool = env::var_os("APPIMAGETOOL").unwrap_or_else(|| "appimagetool".into());
    let status = Command::new(&tool)
        .arg("--no-appstream")
        .arg(&appdir)
        .arg(&destination)
        .env("ARCH", arch)
        .current_dir(workspace)
        .status()
        .with_context(|| {
            format!(
                "run {} (install appimagetool or set APPIMAGETOOL)",
                Path::new(&tool).display()
            )
        })?;
    if !status.success() {
        bail!("appimagetool exited with {status}");
    }
    fs::remove_dir_all(&staging_dir).with_context(|| format!("clean {}", staging_dir.display()))?;
    println!("{}", destination.display());
    Ok(())
}

/// The release binary, building it first unless the caller supplied one.
fn release_binary(workspace: &Path, binary: Option<&Path>) -> Result<PathBuf> {
    let binary = match binary {
        Some(path) => path.to_path_buf(),
        None => {
            build_release(workspace)?;
            target_dir(workspace).join("release").join(BINARY)
        }
    };
    if !binary.is_file() {
        bail!("voidterm binary not found: {}", binary.display());
    }
    Ok(binary)
}

/// Stage the binary, desktop entry, icons, and docs under `root/usr`.
fn stage_usr(workspace: &Path, binary: &Path, root: &Path) -> Result<Vec<icons::IconSize>> {
    let usr = root.join("usr");
    copy(binary, &usr.join("bin").join(BINARY))?;
    copy(
        &workspace.join("packaging/voidterm.desktop"),
        &usr.join("share/applications/voidterm.desktop"),
    )?;
    let logo_path = workspace.join("assets/logo.svg");
    copy(
        &logo_path,
        &usr.join("share/icons/hicolor/scalable/apps/voidterm.svg"),
    )?;
    let logo =
        fs::read_to_string(&logo_path).with_context(|| format!("read {}", logo_path.display()))?;
    let icons = icons::stage(&logo, &usr.join("share/icons/hicolor"))?;

    let doc = usr.join("share/doc/voidterm");
    copy(&workspace.join("README.md"), &doc.join("README.md"))?;
    for license in LICENSES {
        let name = Path::new(license)
            .file_name()
            .expect("license path has a file name");
        copy(&workspace.join(license), &doc.join(name))?;
    }
    Ok(icons)
}

/// The workspace version from `[workspace.package]`.
fn workspace_version(workspace: &Path) -> Result<String> {
    let path = workspace.join("Cargo.toml");
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let manifest: toml::Value =
        toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(|version| version.as_str())
        .map(str::to_owned)
        .context("Cargo.toml has no [workspace.package].version")
}

/// Run the release build whose binary the packages carry.
fn build_release(workspace: &Path) -> Result<()> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--package", "voidterm"])
        .current_dir(workspace)
        .status()
        .context("run cargo build --release --package voidterm")?;
    if !status.success() {
        bail!("cargo build --release --package voidterm failed with {status}");
    }
    Ok(())
}

/// `$CARGO_TARGET_DIR`, or `<workspace>/target`.
fn target_dir(workspace: &Path) -> PathBuf {
    match env::var_os("CARGO_TARGET_DIR") {
        Some(dir) if !dir.is_empty() => {
            let path = PathBuf::from(dir);
            if path.is_absolute() {
                path
            } else {
                workspace.join(path)
            }
        }
        _ => workspace.join("target"),
    }
}

/// Copy one staged file, creating its directory.
fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::copy(from, to).with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Set directories to 0755 and files to 0644, keeping executable files executable,
/// regardless of the caller's umask.
#[cfg(unix)]
fn normalize_modes(root: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fn visit(path: &Path) -> Result<()> {
        let metadata =
            fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Ok(());
        }
        if metadata.is_dir() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))
                .with_context(|| format!("chmod {}", path.display()))?;
            for entry in fs::read_dir(path).with_context(|| format!("read {}", path.display()))? {
                visit(&entry?.path())?;
            }
        } else {
            let executable = metadata.permissions().mode() & 0o111 != 0;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .with_context(|| format!("chmod {}", path.display()))?;
        }
        Ok(())
    }

    visit(root)
}

/// Total file size under `path`.
fn directory_size(path: &Path) -> Result<u64> {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                pending.push(entry.path());
            } else {
                total += metadata.len();
            }
        }
    }
    Ok(total)
}

/// Debian architecture name for this host.
fn deb_arch() -> Result<&'static str> {
    match env::consts::ARCH {
        "x86_64" => Ok("amd64"),
        "aarch64" => Ok("arm64"),
        other => bail!("no Debian architecture mapping for {other}"),
    }
}

/// AppImage architecture name for this host.
fn appimage_arch() -> Result<&'static str> {
    match env::consts::ARCH {
        "x86_64" => Ok("x86_64"),
        "aarch64" => Ok("aarch64"),
        other => bail!("no AppImage architecture mapping for {other}"),
    }
}

/// Every `.rpm` under `RPMS/<arch>/`.
fn built_rpms(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut rpms = Vec::new();
    for arch in fs::read_dir(directory).with_context(|| format!("read {}", directory.display()))? {
        let arch = arch?.path();
        if !arch.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&arch).with_context(|| format!("read {}", arch.display()))? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "rpm") {
                rpms.push(path);
            }
        }
    }
    Ok(rpms)
}
