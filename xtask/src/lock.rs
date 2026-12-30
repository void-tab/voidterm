//! `vendor/ghostty.lock`: the pinned libghostty-vt release and its Zig toolchain.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Lock {
    pub version: String,
    pub source: Artifact,
    pub deps: Artifact,
    pub zig: Zig,
}

#[derive(Debug, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
pub struct Zig {
    pub version: String,
    pub series: String,
    pub targets: BTreeMap<String, Artifact>,
}

impl Lock {
    pub fn load(workspace: &Path) -> Result<Self> {
        let path = workspace.join("vendor/ghostty.lock");
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn source_dir(&self, cache: &Path) -> PathBuf {
        cache
            .join("ghostty/src")
            .join(format!("libghostty-vt-{}", self.version))
    }

    pub fn deps_dir(&self, cache: &Path) -> PathBuf {
        cache
            .join("ghostty/deps")
            .join(format!("libghostty-vt-{}-deps", self.version))
    }

    pub fn download_dir(&self, cache: &Path) -> PathBuf {
        cache.join("ghostty/dl")
    }

    pub fn zig_dir(&self, cache: &Path) -> PathBuf {
        cache
            .join("toolchains")
            .join(format!("zig-{}", self.zig.version))
    }
}
