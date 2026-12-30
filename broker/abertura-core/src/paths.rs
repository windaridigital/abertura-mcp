use anyhow::{bail, Context, Result};
use std::env;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Returns `$XDG_RUNTIME_DIR/abertura/instances` (falling back to `/tmp/abertura-<uid>/instances`).
pub fn instances_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("ABERTURA_INSTANCES_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    if let Ok(runtime) = env::var("XDG_RUNTIME_DIR") {
        if !runtime.trim().is_empty() {
            return PathBuf::from(runtime).join("abertura").join("instances");
        }
    }
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/abertura-{uid}")).join("instances")
}

/// Returns `$XDG_DATA_HOME/abertura/adapters` (default `~/.local/share/abertura/adapters`).
pub fn user_adapters_dir() -> PathBuf {
    if let Ok(data_home) = env::var("XDG_DATA_HOME") {
        if !data_home.trim().is_empty() {
            return PathBuf::from(data_home).join("abertura").join("adapters");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("abertura")
        .join("adapters")
}

/// Ordered adapter search directories (highest precedence first).
pub fn adapter_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dev_paths) = env::var("ABERTURA_ADAPTERS_PATH") {
        for entry in dev_paths.split(':').filter(|s| !s.trim().is_empty()) {
            dirs.push(PathBuf::from(entry));
        }
    }
    dirs.push(user_adapters_dir());
    dirs.push(PathBuf::from("/usr/share/abertura/adapters"));
    dirs
}

/// Returns `$XDG_CONFIG_HOME/abertura/policy.toml`.
pub fn policy_path() -> PathBuf {
    if let Ok(override_path) = env::var("ABERTURA_POLICY_PATH") {
        if !override_path.trim().is_empty() {
            return PathBuf::from(override_path);
        }
    }
    if let Ok(cfg) = env::var("XDG_CONFIG_HOME") {
        if !cfg.trim().is_empty() {
            return PathBuf::from(cfg).join("abertura").join("policy.toml");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".config")
        .join("abertura")
        .join("policy.toml")
}

/// Enforces Folio-style ownership & write-bit security on adapter paths:
/// Must be owned by the current effective user or root, and neither group- nor world-writable.
pub fn check_secure_path(path: &Path) -> Result<()> {
    let meta = fs::metadata(path)
        .with_context(|| format!("failed to stat path {}", path.display()))?;
    let euid = unsafe { libc::geteuid() };
    let uid = meta.uid();
    if uid != euid && uid != 0 {
        bail!(
            "insecure owner on {} (uid={}, expected {} or 0)",
            path.display(),
            uid,
            euid
        );
    }
    let mode = meta.mode();
    if (mode & 0o022) != 0 {
        bail!(
            "insecure permissions {:o} on {} (group/world writable; run chmod go-w)",
            mode & 0o777,
            path.display()
        );
    }
    Ok(())
}

/// Checks whether a binary exists on `$PATH` (or as an explicit executable path).
pub fn binary_in_path(bin: &str) -> bool {
    let candidate = Path::new(bin);
    if candidate.is_absolute() || bin.contains('/') {
        return is_executable(candidate);
    }
    let Ok(path_var) = env::var("PATH") else {
        return false;
    };
    path_var
        .split(':')
        .map(|dir| Path::new(dir).join(bin))
        .any(|p| is_executable(&p))
}

pub fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && (m.mode() & 0o111) != 0)
        .unwrap_or(false)
}
