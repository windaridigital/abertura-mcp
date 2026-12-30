use crate::client::is_instance_alive;
use crate::manifest::{AdapterManifest, AdapterMode, InstanceDescriptor};
use crate::paths::{binary_in_path, check_secure_path};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LoadedAdapter {
    pub manifest: AdapterManifest,
    pub dir: PathBuf,
    pub resolved_command: Option<PathBuf>,
}

impl LoadedAdapter {
    /// Checks static environment/binary preconditions to report whether the adapter is ready.
    pub fn is_available(&self) -> bool {
        if let Some(env_var) = &self.manifest.match_spec.env_var {
            if env::var(env_var).map(|v| v.trim().is_empty()).unwrap_or(true) {
                return false;
            }
        }
        if let Some(bin) = &self.manifest.match_spec.binary_in_path {
            if !binary_in_path(bin) {
                return false;
            }
        }
        true
    }
}

/// Discovers active Tier-1 native app instances in `instances_dir`.
/// Stale descriptors from crashed apps are ignored (and optionally pruned).
pub fn discover_instances(instances_dir: &Path, prune_stale: bool) -> Vec<InstanceDescriptor> {
    let Ok(entries) = fs::read_dir(instances_dir) else {
        return Vec::new();
    };
    let mut live = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(desc) = serde_json::from_str::<InstanceDescriptor>(&raw) else {
            continue;
        };
        if is_instance_alive(&desc) {
            live.push(desc);
        } else if prune_stale {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(&desc.socket);
            if let Some(lock_file) = &desc.lock_file {
                let _ = fs::remove_file(lock_file);
            }
        }
    }

    live.sort_by(|a, b| a.app_id.cmp(&b.app_id).then(a.pid.cmp(&b.pid)));
    live
}

/// Loads a single adapter folder, enforcing manifest validation and Folio-style permission checks.
pub fn load_adapter_dir(dir: &Path) -> Result<LoadedAdapter> {
    let dir = fs::canonicalize(dir)
        .with_context(|| format!("failed to canonicalize {}", dir.display()))?;
    check_secure_path(&dir)?;
    let manifest_path = dir.join("manifest.json");
    check_secure_path(&manifest_path)?;

    let raw = fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: AdapterManifest = serde_json::from_str(&raw)
        .with_context(|| format!("invalid JSON in {}", manifest_path.display()))?;
    manifest.validate()?;

    let resolved_command = if manifest.mode == AdapterMode::Executable {
        let exec = manifest
            .exec
            .as_ref()
            .expect("validated executable adapter has exec");
        let cmd_path = Path::new(&exec.command);
        let resolved = if cmd_path.is_absolute() {
            check_secure_path(cmd_path)?;
            cmd_path.to_path_buf()
        } else if exec.command.starts_with("./") || exec.command.contains('/') {
            let joined = dir.join(cmd_path);
            check_secure_path(&joined)?;
            joined
        } else {
            cmd_path.to_path_buf()
        };
        Some(resolved)
    } else {
        None
    };

    Ok(LoadedAdapter {
        manifest,
        dir: dir.to_path_buf(),
        resolved_command,
    })
}

/// Discovers adapters across ordered search directories (earlier directories win on id collision).
pub fn discover_adapters(search_dirs: &[PathBuf]) -> Vec<LoadedAdapter> {
    let mut by_id: BTreeMap<String, LoadedAdapter> = BTreeMap::new();

    for root in search_dirs {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() || !dir.join("manifest.json").exists() {
                continue;
            }
            match load_adapter_dir(&dir) {
                Ok(adapter) => {
                    by_id.entry(adapter.manifest.id.clone()).or_insert(adapter);
                }
                Err(err) => {
                    eprintln!(
                        "abertura: skipping adapter {}: {err}",
                        dir.display()
                    );
                }
            }
        }
    }

    by_id.into_values().collect()
}
