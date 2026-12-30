use abertura_core::broker::{AdapterPool, BrokerConfig, BrokerEngine};
use abertura_core::discovery::load_adapter_dir;
use abertura_core::manifest::{is_valid_id, trait_contract, AdapterMode};
use abertura_core::mcp::{ResourceDefinition, ToolDefinition};
use abertura_core::paths::{is_executable, user_adapters_dir};
use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "abertura",
    version,
    about = "CLI inspector, adapter scaffolder, verifier, and installer for Abertura"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(ValueEnum, Clone, Debug)]
enum InitMode {
    Declarative,
    Python,
    Shell,
}

#[derive(ValueEnum, Clone, Debug)]
enum ConnectTarget {
    Generic,
    ClaudeCode,
    ClaudeDesktop,
    Cursor,
    Antigravity,
    Zed,
    Socket,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// List live native apps, installed adapters, and currently focused window
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Read structured semantic context of the focused (or specified) app
    Context {
        app_id: Option<String>,
    },
    /// List tools exposed by an app or adapter
    Tools {
        app_id: String,
        #[arg(long)]
        query: Option<String>,
    },
    /// Call a tool on a live app or adapter
    Call {
        app_id: String,
        tool: String,
        /// Optional JSON object of tool arguments (defaults to {})
        arguments: Option<String>,
        #[arg(long)]
        instance_id: Option<String>,
    },
    /// Scaffold a new community adapter folder ready for PR submission
    InitAdapter {
        id: String,
        #[arg(long, value_enum, default_value_t = InitMode::Python)]
        mode: InitMode,
        #[arg(long, default_value = "adapters")]
        dir: PathBuf,
    },
    /// Verify one or more adapter folders against Abertura schemas, permissions, and trait contracts
    Verify {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Build registry/index.json with SHA-256 checksums from an adapters directory
    BuildIndex {
        #[arg(long, default_value = "adapters")]
        adapters_dir: PathBuf,
        #[arg(long, default_value = "registry/index.json")]
        output: PathBuf,
    },
    /// Install an adapter from a local adapters directory into ~/.local/share/abertura/adapters/
    Install {
        id: String,
        #[arg(long, default_value = "adapters")]
        from: PathBuf,
    },
    /// Print ready-to-use MCP connection snippets for AI agents (Claude, Antigravity, Cursor, Zed, etc.)
    Connect {
        #[arg(value_enum, default_value_t = ConnectTarget::Generic)]
        client: ConnectTarget,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistryIndex {
    spec_version: String,
    adapters: Vec<RegistryEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistryEntry {
    id: String,
    name: String,
    description: Option<String>,
    version: String,
    tier: u8,
    mode: AdapterMode,
    traits: Vec<String>,
    capabilities: Vec<String>,
    sha256: String,
    files: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Ls { json: as_json } => {
            let engine = BrokerEngine::new(BrokerConfig::default());
            let data = engine.list_apps().await;
            engine.pool().shutdown_all().await;

            if as_json {
                println!("{}", serde_json::to_string_pretty(&data)?);
            } else {
                if let Some(focused) = data.get("focused_window").filter(|v| !v.is_null()) {
                    let cls = focused
                        .get("app_id")
                        .or_else(|| focused.get("class"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown");
                    let title = focused
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    println!("Focused: {cls} {}", if title.is_empty() { String::new() } else { format!("— {title}") });
                    println!();
                }
                println!("{:<18} {:<6} {:<20} {:<10} {}", "APP ID", "TIER", "KIND", "STATUS", "TRAITS");
                println!("{}", "-".repeat(86));
                if let Some(apps) = data.get("apps").and_then(|v| v.as_array()) {
                    for app in apps {
                        let id = app.get("app_id").and_then(|v| v.as_str()).unwrap_or("-");
                        let tier = app.get("tier").and_then(|v| v.as_u64()).unwrap_or(0);
                        let kind = app.get("kind").and_then(|v| v.as_str()).unwrap_or("-");
                        let avail = app.get("available").and_then(|v| v.as_bool()).unwrap_or(false);
                        let focused = app.get("focused").and_then(|v| v.as_bool()).unwrap_or(false);
                        let status = if focused {
                            "focused"
                        } else if avail {
                            "ready"
                        } else {
                            "inactive"
                        };
                        let traits = app
                            .get("traits")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str())
                                    .map(|t| t.trim_start_matches("org.abertura.trait."))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        println!("{id:<18} T{tier:<5} {kind:<20} {status:<10} {traits}");
                    }
                }
            }
        }
        Commands::Context { app_id } => {
            let engine = BrokerEngine::new(BrokerConfig::default());
            let ctx = engine.get_context(app_id.as_deref()).await?;
            engine.pool().shutdown_all().await;
            println!("{}", serde_json::to_string_pretty(&ctx)?);
        }
        Commands::Tools { app_id, query } => {
            let engine = BrokerEngine::new(BrokerConfig::default());
            let tools = engine.list_tools(&app_id, query.as_deref()).await?;
            engine.pool().shutdown_all().await;
            println!("{}", serde_json::to_string_pretty(&tools)?);
        }
        Commands::Call {
            app_id,
            tool,
            arguments,
            instance_id,
        } => {
            let engine = BrokerEngine::new(BrokerConfig::default());
            let args: Map<String, Value> = match arguments {
                Some(raw) => serde_json::from_str(&raw)
                    .with_context(|| format!("invalid JSON arguments: {raw}"))?,
                None => Map::new(),
            };
            let res = engine
                .call_tool(&app_id, &tool, args, instance_id.as_deref())
                .await?;
            engine.pool().shutdown_all().await;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Commands::InitAdapter { id, mode, dir } => {
            cmd_init_adapter(&id, mode, &dir)?;
        }
        Commands::Verify { paths } => {
            let mut failures = 0usize;
            for path in paths {
                match verify_adapter(&path).await {
                    Ok(summary) => println!("PASS  {} ({})", path.display(), summary),
                    Err(err) => {
                        eprintln!("FAIL  {}: {err}", path.display());
                        failures += 1;
                    }
                }
            }
            if failures > 0 {
                bail!("{failures} adapter(s) failed verification");
            }
        }
        Commands::BuildIndex {
            adapters_dir,
            output,
        } => {
            cmd_build_index(&adapters_dir, &output)?;
        }
        Commands::Install { id, from } => {
            cmd_install_adapter(&id, &from).await?;
        }
        Commands::Connect { client } => {
            cmd_connect(client)?;
        }
    }

    Ok(())
}

fn cmd_init_adapter(id: &str, mode: InitMode, base_dir: &Path) -> Result<()> {
    if !is_valid_id(id) {
        bail!("invalid adapter id '{id}' (use lowercase letters, digits, and dashes)");
    }
    let target = base_dir.join(id);
    if target.exists() {
        bail!("target directory {} already exists", target.display());
    }
    fs::create_dir_all(&target)?;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;

    match mode {
        InitMode::Declarative => {
            let manifest = json!({
                "spec_version": "0.1",
                "id": id,
                "name": format!("{id} Adapter"),
                "description": format!("Zero-code declarative Abertura adapter for {id}"),
                "version": "0.1.0",
                "tier": 2,
                "mode": "declarative",
                "traits": [],
                "capabilities": ["exec"],
                "match": {
                    "app_ids": [id]
                },
                "tools": [
                    {
                        "name": "ping",
                        "description": "Example read-only command",
                        "annotations": {
                            "readOnlyHint": true,
                            "destructiveHint": false
                        },
                        "inputSchema": {
                            "type": "object",
                            "properties": {}
                        },
                        "exec": {
                            "argv": ["echo", format!("hello from {id}")],
                            "output": "text",
                            "timeout_ms": 2000
                        }
                    }
                ]
            });
            let manifest_path = target.join("manifest.json");
            fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)? + "\n")?;
            fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644))?;
        }
        InitMode::Python => {
            let manifest = json!({
                "spec_version": "0.1",
                "id": id,
                "name": format!("{id} Adapter"),
                "description": format!("Abertura MCP adapter for {id}"),
                "version": "0.1.0",
                "tier": 2,
                "mode": "executable",
                "traits": ["org.abertura.trait.context.v1"],
                "capabilities": ["ipc"],
                "match": {
                    "app_ids": [id]
                },
                "exec": {
                    "command": "./adapter.py",
                    "args": [],
                    "idle_timeout_secs": 120,
                    "request_timeout_ms": 5000
                }
            });
            let manifest_path = target.join("manifest.json");
            fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)? + "\n")?;
            fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644))?;

            let script = format!(
                r#"#!/usr/bin/env python3
import os
import sys

for candidate in (
    os.environ.get("ABERTURA_SDK_PATH", ""),
    os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "sdks", "python")),
    os.path.expanduser("~/.local/share/abertura/sdk"),
):
    if candidate and os.path.isdir(candidate) and candidate not in sys.path:
        sys.path.insert(0, candidate)

from abertura_sdk import AberturaAdapter

app = AberturaAdapter(name="{id}", version="0.1.0")


@app.context
def get_context():
    return {{"adapter": "{id}", "status": "ready"}}


@app.tool(
    name="ping",
    description="Example read-only tool for {id}",
    input_schema={{"type": "object", "properties": {{}}}},
    read_only=True,
)
def ping(args):
    return {{"ok": True, "adapter": "{id}"}}


if __name__ == "__main__":
    app.run_stdio()
"#
            );
            let script_path = target.join("adapter.py");
            fs::write(&script_path, script)?;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))?;
        }
        InitMode::Shell => {
            let manifest = json!({
                "spec_version": "0.1",
                "id": id,
                "name": format!("{id} Adapter"),
                "description": format!("Shell MCP adapter for {id}"),
                "version": "0.1.0",
                "tier": 2,
                "mode": "executable",
                "traits": [],
                "capabilities": ["exec"],
                "match": { "app_ids": [id] },
                "exec": { "command": "./adapter.sh", "args": [] }
            });
            let manifest_path = target.join("manifest.json");
            fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)? + "\n")?;
            fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644))?;

            let script = r#"#!/usr/bin/env bash
set -euo pipefail
while IFS= read -r line; do
  [ -z "$line" ] && continue
  id=$(printf '%s' "$line" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(json.dumps(d.get("id")))')
  method=$(printf '%s' "$line" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("method",""))')
  [ "$id" = "null" ] && continue
  case "$method" in
    initialize)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"shell-adapter","version":"0.1.0"}}}\n' "$id"
      ;;
    tools/list)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"ping","description":"Shell ping","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true,"destructiveHint":false}}]}}\n' "$id"
      ;;
    tools/call)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"{\"ok\":true}"}],"structuredContent":{"ok":true},"isError":false}}\n' "$id"
      ;;
    *)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"method not found"}}\n' "$id"
      ;;
  esac
done
"#;
            let script_path = target.join("adapter.sh");
            fs::write(&script_path, script)?;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))?;
        }
    }

    let readme = format!(
        "# `{id}` Abertura Adapter\n\nVerify locally:\n```bash\nabertura verify {}\n```\n",
        target.display()
    );
    let readme_path = target.join("README.md");
    fs::write(&readme_path, readme)?;
    fs::set_permissions(&readme_path, fs::Permissions::from_mode(0o644))?;

    println!("Scaffolded adapter at {}", target.display());
    Ok(())
}

async fn verify_adapter(dir: &Path) -> Result<String> {
    if !dir.is_dir() {
        bail!("not a directory");
    }
    let loaded = load_adapter_dir(dir)?;
    let folder_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("cannot determine directory name"))?;
    if folder_name != loaded.manifest.id {
        bail!(
            "folder name '{}' does not match manifest.id '{}'",
            folder_name,
            loaded.manifest.id
        );
    }

    let mut exposed_tools: HashSet<String> = HashSet::new();
    let mut exposed_resources: HashSet<String> = HashSet::new();

    match loaded.manifest.mode {
        AdapterMode::Declarative => {
            for tool in &loaded.manifest.tools {
                if tool.annotations.is_none() {
                    bail!("tool '{}' must declare annotations (readOnlyHint/destructiveHint)", tool.name);
                }
                exposed_tools.insert(tool.name.clone());
            }
            if loaded.manifest.context_tool.is_some() {
                exposed_resources.insert("abertura://context".to_string());
            }
        }
        AdapterMode::Executable => {
            let cmd = loaded
                .resolved_command
                .as_ref()
                .ok_or_else(|| anyhow!("missing executable path"))?;
            if (cmd.is_absolute() || cmd.to_string_lossy().contains('/')) && !is_executable(cmd) {
                bail!("command {} is not executable (run chmod +x)", cmd.display());
            }

            let pool = AdapterPool::new();
            let tools_resp = pool.call(&loaded, "tools/list", Some(json!({}))).await?;
            if let Some(err) = tools_resp.error {
                pool.shutdown_all().await;
                bail!("tools/list returned error {}: {}", err.code, err.message);
            }
            let tools_val = tools_resp
                .result
                .unwrap_or_else(|| json!({}))
                .get("tools")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let tools: Vec<ToolDefinition> = serde_json::from_value(tools_val)
                .context("adapter returned malformed tools array")?;

            if tools.is_empty() {
                pool.shutdown_all().await;
                bail!("executable adapter returned zero tools");
            }
            for t in &tools {
                if t.annotations.is_none() {
                    pool.shutdown_all().await;
                    bail!(
                        "tool '{}' missing annotations (must specify readOnlyHint/destructiveHint)",
                        t.name
                    );
                }
                exposed_tools.insert(t.name.clone());
            }

            let res_resp = pool.call(&loaded, "resources/list", Some(json!({}))).await;
            pool.shutdown_all().await;

            if let Ok(resp) = res_resp {
                if let Some(res_arr) = resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("resources"))
                    .cloned()
                {
                    if let Ok(resources) = serde_json::from_value::<Vec<ResourceDefinition>>(res_arr) {
                        for r in resources {
                            exposed_resources.insert(r.uri);
                        }
                    }
                }
            }
        }
    }

    // Verify every declared Standard Trait contract
    for trait_id in &loaded.manifest.traits {
        if let Some(contract) = trait_contract(trait_id) {
            for req_tool in contract.required_tools {
                if !exposed_tools.contains(*req_tool) {
                    bail!(
                        "adapter declares trait '{}' but is missing required tool '{}'",
                        trait_id,
                        req_tool
                    );
                }
            }
            for req_res in contract.required_resources {
                if !exposed_resources.contains(*req_res) {
                    bail!(
                        "adapter declares trait '{}' but is missing required resource '{}'",
                        trait_id,
                        req_res
                    );
                }
            }
        }
    }

    Ok(format!(
        "id={}, mode={:?}, tools={}, traits={}",
        loaded.manifest.id,
        loaded.manifest.mode,
        exposed_tools.len(),
        loaded.manifest.traits.len()
    ))
}

fn hash_adapter_dir(dir: &Path) -> Result<(String, Vec<String>)> {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    collect_files(dir, dir, &mut files)?;

    let mut hasher = Sha256::new();
    let mut names = Vec::with_capacity(files.len());
    for (rel, bytes) in files {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(&bytes);
        hasher.update(b"\0");
        names.push(rel);
    }
    Ok((hex::encode(hasher.finalize()), names))
}

fn collect_files(root: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "__pycache__" || name_str.ends_with(".pyc") || name_str.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, fs::read(&path)?);
        }
    }
    Ok(())
}

fn cmd_build_index(adapters_dir: &Path, output: &Path) -> Result<()> {
    let mut entries = Vec::new();
    let mut dirs: Vec<PathBuf> = fs::read_dir(adapters_dir)
        .with_context(|| format!("failed to read {}", adapters_dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("manifest.json").exists())
        .collect();
    dirs.sort();

    for dir in dirs {
        let loaded = load_adapter_dir(&dir)?;
        let (sha256, files) = hash_adapter_dir(&dir)?;
        entries.push(RegistryEntry {
            id: loaded.manifest.id,
            name: loaded.manifest.name,
            description: loaded.manifest.description,
            version: loaded.manifest.version,
            tier: loaded.manifest.tier,
            mode: loaded.manifest.mode,
            traits: loaded.manifest.traits,
            capabilities: loaded.manifest.capabilities,
            sha256,
            files,
        });
    }

    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let index = RegistryIndex {
        spec_version: "0.1".to_string(),
        adapters: entries,
    };
    fs::write(output, serde_json::to_string_pretty(&index)? + "\n")?;
    println!(
        "Wrote {} adapter(s) to {}",
        index.adapters.len(),
        output.display()
    );
    Ok(())
}

async fn cmd_install_adapter(id: &str, from: &Path) -> Result<()> {
    let src = from.join(id);
    if !src.is_dir() {
        bail!("adapter '{}' not found in {}", id, from.display());
    }
    // Verify before installing!
    let summary = verify_adapter(&src).await?;

    let dest_root = user_adapters_dir();
    fs::create_dir_all(&dest_root)?;
    fs::set_permissions(&dest_root, fs::Permissions::from_mode(0o755))?;

    let dest = dest_root.join(id);
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    copy_dir_secure(&src, &dest)?;

    // Also install the lightweight Python SDK helper if present alongside the adapters repo
    if let Ok(from_abs) = fs::canonicalize(from) {
        if let Some(repo_root) = from_abs.parent() {
            let sdk_src = repo_root.join("sdks").join("python").join("abertura_sdk.py");
            if sdk_src.is_file() {
                if let Some(abertura_data_dir) = dest_root.parent() {
                    let sdk_dir = abertura_data_dir.join("sdk");
                    fs::create_dir_all(&sdk_dir)?;
                    fs::set_permissions(&sdk_dir, fs::Permissions::from_mode(0o755))?;
                    let sdk_dst = sdk_dir.join("abertura_sdk.py");
                    fs::copy(&sdk_src, &sdk_dst)?;
                    fs::set_permissions(&sdk_dst, fs::Permissions::from_mode(0o644))?;
                }
            }
        }
    }

    println!("Installed '{}' to {} ({})", id, dest.display(), summary);
    Ok(())
}

fn copy_dir_secure(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    fs::set_permissions(dst, fs::Permissions::from_mode(0o755))?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "__pycache__" || name_str.ends_with(".pyc") {
            continue;
        }
        let s = entry.path();
        let d = dst.join(name);
        if s.is_dir() {
            copy_dir_secure(&s, &d)?;
        } else if s.is_file() {
            fs::copy(&s, &d)?;
            let src_mode = fs::metadata(&s)?.permissions().mode();
            // Strip group/world write bits while preserving execute bit
            let clean_mode = if (src_mode & 0o100) != 0 { 0o755 } else { 0o644 };
            fs::set_permissions(&d, fs::Permissions::from_mode(clean_mode))?;
        }
    }
    Ok(())
}

fn resolve_aberturad_bin() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("aberturad");
            if sibling.is_file() {
                return sibling.display().to_string();
            }
        }
    }
    "aberturad".to_string()
}

fn cmd_connect(client: ConnectTarget) -> Result<()> {
    let bin = resolve_aberturad_bin();
    match client {
        ConnectTarget::ClaudeCode => {
            println!("# Register Abertura once in Claude Code:");
            println!("claude mcp add abertura -- {bin} --stdio");
        }
        ConnectTarget::ClaudeDesktop => {
            let cfg = json!({
                "mcpServers": {
                    "abertura": {
                        "command": bin,
                        "args": ["--stdio"]
                    }
                }
            });
            println!("# Add to ~/.config/Claude/claude_desktop_config.json:");
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConnectTarget::Cursor => {
            let cfg = json!({
                "mcpServers": {
                    "abertura": {
                        "command": bin,
                        "args": ["--stdio"]
                    }
                }
            });
            println!("# Add to ~/.cursor/mcp.json (or .cursor/mcp.json):");
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConnectTarget::Antigravity => {
            let cfg = json!({
                "mcpServers": {
                    "abertura": {
                        "command": bin,
                        "args": ["--stdio"]
                    }
                }
            });
            println!("# Add to your Antigravity MCP config:");
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConnectTarget::Zed => {
            let cfg = json!({
                "context_servers": {
                    "abertura": {
                        "command": {
                            "path": bin,
                            "args": ["--stdio"]
                        }
                    }
                }
            });
            println!("# Add to ~/.config/zed/settings.json:");
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConnectTarget::Socket => {
            println!("# Run Abertura broker on a local Unix Domain Socket for custom agents:");
            println!("{bin} --socket \"${{XDG_RUNTIME_DIR}}/abertura/broker.sock\"");
        }
        ConnectTarget::Generic => {
            let cfg = json!({
                "mcpServers": {
                    "abertura": {
                        "command": bin,
                        "args": ["--stdio"]
                    }
                }
            });
            println!("# Add to any MCP-compatible AI client (or run `abertura connect claude-code|cursor|zed|antigravity|socket`):");
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
    }
    Ok(())
}
