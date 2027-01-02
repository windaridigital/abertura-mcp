use crate::client::{call_unix_socket, run_declarative_tool};
use crate::discovery::{discover_adapters, discover_instances, LoadedAdapter};
use crate::manifest::{AdapterMode, InstanceDescriptor};
use crate::mcp::{JsonRpcRequest, JsonRpcResponse, ToolDefinition, PROTOCOL_VERSION};
use crate::paths::{adapter_search_dirs, instances_dir};
use crate::policy::{PolicyConfig, PolicyDecision};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tokio::time::timeout;

struct RunningAdapter {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last_used: Instant,
    idle_timeout: Duration,
    request_timeout: Duration,
    next_id: u64,
}

impl RunningAdapter {
    async fn spawn(adapter: &LoadedAdapter) -> Result<Self> {
        let exec = adapter
            .manifest
            .exec
            .as_ref()
            .ok_or_else(|| anyhow!("adapter '{}' has no exec config", adapter.manifest.id))?;
        let program = adapter
            .resolved_command
            .as_ref()
            .ok_or_else(|| anyhow!("adapter '{}' missing resolved command", adapter.manifest.id))?;

        let mut cmd = Command::new(program);
        cmd.args(&exec.args)
            .current_dir(&adapter.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn adapter '{}' ({})", adapter.manifest.id, program.display()))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("missing child stdin"))?;
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("missing child stdout"))?,
        );

        let mut running = Self {
            child,
            stdin,
            stdout,
            last_used: Instant::now(),
            idle_timeout: Duration::from_secs(exec.idle_timeout_secs),
            request_timeout: Duration::from_millis(exec.request_timeout_ms),
            next_id: 1,
        };

        // Handshake with MCP initialize
        let init_params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "aberturad", "version": env!("CARGO_PKG_VERSION") }
        });
        let _ = running.request("initialize", Some(init_params)).await?;
        running
            .notify("notifications/initialized", Some(json!({})))
            .await?;

        Ok(running)
    }

    async fn notify(&mut self, method: &str, params: Option<Value>) -> Result<()> {
        let req = JsonRpcRequest::notification(method, params);
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Option<Value>) -> Result<JsonRpcResponse> {
        let id = self.next_id;
        self.next_id += 1;
        let req = JsonRpcRequest::new(id, method, params);
        let mut payload = serde_json::to_string(&req)?;
        payload.push('\n');

        let resp = timeout(self.request_timeout, async {
            self.stdin.write_all(payload.as_bytes()).await?;
            self.stdin.flush().await?;

            let mut line = String::new();
            loop {
                line.clear();
                let n = self.stdout.read_line(&mut line).await?;
                if n == 0 {
                    bail!("adapter exited before replying to '{}'", method);
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                // Skip server-to-client notifications without an id
                let val: Value = serde_json::from_str(trimmed)
                    .with_context(|| format!("non-JSON output from adapter: {trimmed}"))?;
                if val.get("id").is_none() {
                    continue;
                }
                let parsed: JsonRpcResponse = serde_json::from_value(val)?;
                return Ok(parsed);
            }
        })
        .await
        .map_err(|_| anyhow!("adapter timed out responding to '{}'", method))??;

        self.last_used = Instant::now();
        Ok(resp)
    }

    fn is_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

/// Lazy-activating pool of executable adapters with automatic idle hibernation.
#[derive(Clone, Default)]
pub struct AdapterPool {
    inner: Arc<Mutex<HashMap<String, Arc<Mutex<RunningAdapter>>>>>,
}

impl AdapterPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn call(
        &self,
        adapter: &LoadedAdapter,
        method: &str,
        params: Option<Value>,
    ) -> Result<JsonRpcResponse> {
        let handle = {
            let mut map = self.inner.lock().await;
            if let Some(existing) = map.get(&adapter.manifest.id).cloned() {
                let mut guard = existing.lock().await;
                if guard.is_exited() {
                    drop(guard);
                    map.remove(&adapter.manifest.id);
                    let spawned = Arc::new(Mutex::new(RunningAdapter::spawn(adapter).await?));
                    map.insert(adapter.manifest.id.clone(), spawned.clone());
                    spawned
                } else {
                    drop(guard);
                    existing
                }
            } else {
                let spawned = Arc::new(Mutex::new(RunningAdapter::spawn(adapter).await?));
                map.insert(adapter.manifest.id.clone(), spawned.clone());
                spawned
            }
        };

        let mut guard = handle.lock().await;
        match guard.request(method, params).await {
            Ok(resp) => Ok(resp),
            Err(err) => {
                // Evict dead/wedged adapter on error so next call gets a clean respawn
                let _ = guard.child.kill().await;
                drop(guard);
                self.inner.lock().await.remove(&adapter.manifest.id);
                Err(err)
            }
        }
    }

    /// Terminates any adapter that has exceeded its `idle_timeout_secs`.
    pub async fn reap_idle(&self) -> usize {
        let entries: Vec<(String, Arc<Mutex<RunningAdapter>>)> = {
            let map = self.inner.lock().await;
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        let mut reaped = 0;
        for (id, handle) in entries {
            let expired = {
                let mut guard = handle.lock().await;
                if guard.is_exited() || guard.last_used.elapsed() >= guard.idle_timeout {
                    let _ = guard.child.kill().await;
                    true
                } else {
                    false
                }
            };
            if expired {
                self.inner.lock().await.remove(&id);
                reaped += 1;
            }
        }
        reaped
    }

    pub async fn shutdown_all(&self) {
        let entries: Vec<Arc<Mutex<RunningAdapter>>> = {
            let mut map = self.inner.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        for handle in entries {
            let mut guard = handle.lock().await;
            let _ = guard.child.kill().await;
        }
    }
}

#[derive(Clone)]
pub struct BrokerConfig {
    pub instances_dir: PathBuf,
    pub adapter_dirs: Vec<PathBuf>,
    pub policy: PolicyConfig,
}

impl Default for BrokerConfig {
    fn default() -> Self {
        Self {
            instances_dir: instances_dir(),
            adapter_dirs: adapter_search_dirs(),
            policy: PolicyConfig::load_default(),
        }
    }
}

#[derive(Clone)]
pub struct BrokerEngine {
    config: BrokerConfig,
    pool: AdapterPool,
    mounted_apps: Arc<Mutex<BTreeSet<String>>>,
    req_counter: Arc<AtomicU64>,
}

impl BrokerEngine {
    pub fn new(config: BrokerConfig) -> Self {
        Self {
            config,
            pool: AdapterPool::new(),
            mounted_apps: Arc::new(Mutex::new(BTreeSet::new())),
            req_counter: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn pool(&self) -> AdapterPool {
        self.pool.clone()
    }

    pub fn policy(&self) -> &PolicyConfig {
        &self.config.policy
    }

    fn next_id(&self) -> u64 {
        self.req_counter.fetch_add(1, Ordering::Relaxed)
    }

    pub fn live_instances(&self) -> Vec<InstanceDescriptor> {
        discover_instances(&self.config.instances_dir, true)
            .into_iter()
            .filter(|inst| !self.config.policy.is_app_denied(&inst.app_id))
            .collect()
    }

    pub fn adapters(&self) -> Vec<LoadedAdapter> {
        discover_adapters(&self.config.adapter_dirs)
            .into_iter()
            .filter(|a| !self.config.policy.is_app_denied(&a.manifest.id))
            .collect()
    }

    /// Queries the active `window.v1` provider (e.g. hyprland) for focused window metadata.
    pub async fn get_focused_window(&self) -> Option<Value> {
        let adapters = self.adapters();
        let win_adapter = adapters.iter().find(|a| {
            a.is_available()
                && a.manifest
                    .traits
                    .iter()
                    .any(|t| t == "org.abertura.trait.window.v1")
        })?;

        let res = self
            .invoke_adapter_tool(win_adapter, "get_focused_window", Map::new())
            .await
            .ok()?;

        // Check if the focused window belongs to a denylisted app!
        if let Some(app_id) = res
            .get("app_id")
            .or_else(|| res.get("class"))
            .and_then(|v| v.as_str())
        {
            if self.config.policy.is_app_denied(app_id) {
                return Some(json!({
                    "app_id": "redacted",
                    "redacted": true,
                    "reason": "focused app is in Abertura security denylist"
                }));
            }
        }
        Some(res)
    }

    pub async fn list_apps(&self) -> Value {
        let instances = self.live_instances();
        let adapters = self.adapters();
        let focused = self.get_focused_window().await;
        let focused_app_id = focused
            .as_ref()
            .and_then(|w| w.get("app_id").or_else(|| w.get("class")))
            .and_then(|v| v.as_str())
            .map(|s| s.to_ascii_lowercase());

        let mut apps = Vec::new();
        for inst in &instances {
            let is_focused = focused_app_id
                .as_deref()
                .map(|f| f == inst.app_id.to_ascii_lowercase())
                .unwrap_or(false);
            apps.push(json!({
                "app_id": inst.app_id,
                "instance_id": inst.instance_id(),
                "name": inst.name,
                "tier": 1,
                "kind": "native",
                "pid": inst.pid,
                "traits": inst.traits,
                "focused": is_focused,
                "available": true,
            }));
        }

        for adapter in &adapters {
            let is_focused = focused_app_id
                .as_deref()
                .map(|f| {
                    f == adapter.manifest.id.to_ascii_lowercase()
                        || adapter
                            .manifest
                            .match_spec
                            .app_ids
                            .iter()
                            .any(|m| m.to_ascii_lowercase() == f)
                })
                .unwrap_or(false);
            apps.push(json!({
                "app_id": adapter.manifest.id,
                "name": adapter.manifest.name,
                "description": adapter.manifest.description,
                "tier": adapter.manifest.tier,
                "kind": match adapter.manifest.mode {
                    AdapterMode::Declarative => "adapter:declarative",
                    AdapterMode::Executable => "adapter:executable",
                },
                "traits": adapter.manifest.traits,
                "focused": is_focused,
                "available": adapter.is_available(),
            }));
        }

        json!({
            "focused_window": focused,
            "apps": apps,
        })
    }

    pub async fn get_context(&self, app_id: Option<&str>) -> Result<Value> {
        let focused = self.get_focused_window().await;
        let target_id = match app_id {
            Some(id) => id.to_string(),
            None => {
                if let Some(w) = &focused {
                    if w.get("redacted").and_then(|v| v.as_bool()).unwrap_or(false) {
                        return Ok(w.clone());
                    }
                    if let Some(cls) = w
                        .get("app_id")
                        .or_else(|| w.get("class"))
                        .and_then(|v| v.as_str())
                    {
                        cls.to_string()
                    } else {
                        return Ok(json!({ "focused_window": focused, "context": null }));
                    }
                } else {
                    // No compositor focus provider available; fall back to first live Tier-1 instance
                    let instances = self.live_instances();
                    if let Some(first) = instances.first() {
                        first.app_id.clone()
                    } else {
                        return Ok(json!({
                            "focused_window": null,
                            "context": null,
                            "note": "No active compositor focus provider or Tier-1 app running."
                        }));
                    }
                }
            }
        };

        if self.config.policy.is_app_denied(&target_id) {
            bail!("access to app '{}' is denied by Abertura security policy", target_id);
        }

        // 1. Try Tier-1 live native app
        if let Some(inst) = self.find_instance(&target_id, None) {
            let ctx = self.read_instance_context(&inst).await?;
            return Ok(json!({
                "app_id": inst.app_id,
                "instance_id": inst.instance_id(),
                "tier": 1,
                "focused_window": focused,
                "context": ctx,
            }));
        }

        // 2. Try Tier-2 matching adapter
        let adapters = self.adapters();
        if let Some(adapter) = find_matching_adapter(&adapters, &target_id) {
            if adapter.is_available() {
                let ctx = self.read_adapter_context(adapter).await?;
                return Ok(json!({
                    "app_id": target_id,
                    "adapter": adapter.manifest.id,
                    "tier": adapter.manifest.tier,
                    "focused_window": focused,
                    "context": ctx,
                }));
            }
        }

        // 3. Try Tier-3 AT-SPI2 universal fallback
        if let Some(atspi) = adapters
            .iter()
            .find(|a| a.manifest.id == "atspi2" && a.is_available())
        {
            let mut args = Map::new();
            args.insert("app_id".to_string(), Value::String(target_id.clone()));
            if let Ok(snapshot) = self.invoke_adapter_tool(atspi, "snapshot_app", args).await {
                return Ok(json!({
                    "app_id": target_id,
                    "adapter": "atspi2",
                    "tier": 3,
                    "focused_window": focused,
                    "context": snapshot,
                }));
            }
        }

        Ok(json!({
            "app_id": target_id,
            "tier": null,
            "focused_window": focused,
            "context": null,
            "note": "No native Abertura instance or adapter matched this app."
        }))
    }

    pub async fn list_tools(&self, app_id: &str, query: Option<&str>) -> Result<Vec<ToolDefinition>> {
        if self.config.policy.is_app_denied(app_id) {
            bail!("access to app '{}' is denied by Abertura security policy", app_id);
        }

        let mut tools = if let Some(inst) = self.find_instance(app_id, None) {
            self.list_instance_tools(&inst).await?
        } else {
            let adapters = self.adapters();
            if let Some(adapter) = find_matching_adapter(&adapters, app_id) {
                if !adapter.is_available() {
                    bail!(
                        "adapter '{}' is installed but unavailable in this environment",
                        adapter.manifest.id
                    );
                }
                self.list_adapter_tools(adapter).await?
            } else if let Some(inst) = self.try_cold_start(&adapters, app_id).await? {
                self.list_instance_tools(&inst).await?
            } else {
                bail!("no live instance or adapter found for '{}'", app_id);
            }
        };

        if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            let needle = q.to_ascii_lowercase();
            tools.retain(|t| {
                t.name.to_ascii_lowercase().contains(&needle)
                    || t.description.to_ascii_lowercase().contains(&needle)
            });
        }

        Ok(tools)
    }

    pub async fn call_tool(
        &self,
        app_id: &str,
        tool_name: &str,
        arguments: Map<String, Value>,
        instance_id: Option<&str>,
    ) -> Result<Value> {
        self.call_tool_confirmed(app_id, tool_name, arguments, instance_id, false)
            .await
    }

    pub async fn call_tool_confirmed(
        &self,
        app_id: &str,
        tool_name: &str,
        arguments: Map<String, Value>,
        instance_id: Option<&str>,
        confirmed: bool,
    ) -> Result<Value> {
        if self.config.policy.is_app_denied(app_id) {
            bail!("access to app '{}' is denied by Abertura security policy", app_id);
        }

        // Look up tool metadata to enforce security annotations
        let tools = self.list_tools(app_id, None).await?;
        let tool_meta = tools.iter().find(|t| t.name == tool_name);
        let decision = self
            .config
            .policy
            .evaluate(app_id, tool_meta.and_then(|t| t.annotations.as_ref()));

        match decision {
            PolicyDecision::Deny => {
                bail!(
                    "policy denied tool '{}.{}' (destructive or restricted by ~/.config/abertura/policy.toml)",
                    app_id,
                    tool_name
                );
            }
            PolicyDecision::Confirm if !confirmed => {
                bail!(
                    "tool '{}.{}' requires explicit user confirmation per ~/.config/abertura/policy.toml",
                    app_id,
                    tool_name
                );
            }
            PolicyDecision::Confirm | PolicyDecision::Allow => {}
        }

        if let Some(inst) = self.find_instance(app_id, instance_id) {
            let req = JsonRpcRequest::new(
                self.next_id(),
                "tools/call",
                Some(json!({
                    "name": tool_name,
                    "arguments": arguments,
                })),
            );
            let resp = call_unix_socket(
                &PathBuf::from(&inst.socket),
                &req,
                Duration::from_secs(10),
            )
            .await?;
            return extract_tool_response(resp);
        }

        let adapters = self.adapters();
        let adapter = find_matching_adapter(&adapters, app_id)
            .ok_or_else(|| anyhow!("no live instance or adapter found for '{}'", app_id))?;
        if !adapter.is_available() {
            bail!("adapter '{}' is unavailable in this environment", adapter.manifest.id);
        }
        self.invoke_adapter_tool(adapter, tool_name, arguments).await
    }

    pub async fn mount_app(&self, app_id: &str) -> Result<Vec<ToolDefinition>> {
        let tools = self.list_tools(app_id, None).await?;
        self.mounted_apps.lock().await.insert(app_id.to_string());
        Ok(tools)
    }

    pub async fn mounted_tools(&self) -> Vec<ToolDefinition> {
        let mounted: Vec<String> = self.mounted_apps.lock().await.iter().cloned().collect();
        let mut out = Vec::new();
        for app_id in mounted {
            if let Ok(tools) = self.list_tools(&app_id, None).await {
                for mut t in tools {
                    t.name = format!("{app_id}__{}", t.name);
                    out.push(t);
                }
            }
        }
        out
    }

    fn find_instance(
        &self,
        app_id: &str,
        instance_id: Option<&str>,
    ) -> Option<InstanceDescriptor> {
        let needle = app_id.to_ascii_lowercase();
        let instances = self.live_instances();
        if let Some(target_inst) = instance_id {
            return instances
                .into_iter()
                .find(|i| i.instance_id() == target_inst);
        }
        instances
            .into_iter()
            .find(|i| i.app_id.to_ascii_lowercase() == needle)
    }

    /// Cold-starts an installed desktop app via the `launcher` adapter and waits up to 4s
    /// for its Tier-1 Abertura Unix socket to register.
    async fn try_cold_start(
        &self,
        adapters: &[LoadedAdapter],
        app_id: &str,
    ) -> Result<Option<InstanceDescriptor>> {
        if !self.config.policy.auto_launch
            || self.config.policy.is_app_denied(app_id)
            || app_id.eq_ignore_ascii_case("launcher")
        {
            return Ok(None);
        }

        let Some(launcher) = adapters
            .iter()
            .find(|a| a.manifest.id == "launcher" && a.is_available())
        else {
            return Ok(None);
        };

        let mut args = Map::new();
        args.insert("app_id".to_string(), Value::String(app_id.to_string()));
        if self.invoke_adapter_tool(launcher, "launch_app", args).await.is_err() {
            return Ok(None);
        }

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if let Some(inst) = self.find_instance(app_id, None) {
                return Ok(Some(inst));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        bail!(
            "launched '{}', but it did not register a Tier-1 Abertura instance within 4s",
            app_id
        );
    }

    async fn list_instance_tools(&self, inst: &InstanceDescriptor) -> Result<Vec<ToolDefinition>> {
        let req = JsonRpcRequest::new(self.next_id(), "tools/list", Some(json!({})));
        let resp = call_unix_socket(&PathBuf::from(&inst.socket), &req, Duration::from_secs(5))
            .await?;
        parse_tools_list_response(resp)
    }

    async fn read_instance_context(&self, inst: &InstanceDescriptor) -> Result<Value> {
        let req = JsonRpcRequest::new(
            self.next_id(),
            "resources/read",
            Some(json!({ "uri": "abertura://context" })),
        );
        let resp = call_unix_socket(&PathBuf::from(&inst.socket), &req, Duration::from_secs(5))
            .await?;
        parse_resource_read_response(resp)
    }

    async fn list_adapter_tools(&self, adapter: &LoadedAdapter) -> Result<Vec<ToolDefinition>> {
        match adapter.manifest.mode {
            AdapterMode::Declarative => Ok(adapter
                .manifest
                .tools
                .iter()
                .map(|t| t.to_mcp_tool())
                .collect()),
            AdapterMode::Executable => {
                let resp = self
                    .pool
                    .call(adapter, "tools/list", Some(json!({})))
                    .await?;
                parse_tools_list_response(resp)
            }
        }
    }

    async fn read_adapter_context(&self, adapter: &LoadedAdapter) -> Result<Value> {
        match adapter.manifest.mode {
            AdapterMode::Declarative => {
                if let Some(ctx_tool) = &adapter.manifest.context_tool {
                    self.invoke_adapter_tool(adapter, ctx_tool, Map::new()).await
                } else {
                    Ok(json!({ "adapter": adapter.manifest.id, "mode": "declarative" }))
                }
            }
            AdapterMode::Executable => {
                let resp = self
                    .pool
                    .call(
                        adapter,
                        "resources/read",
                        Some(json!({ "uri": "abertura://context" })),
                    )
                    .await?;
                parse_resource_read_response(resp)
            }
        }
    }

    async fn invoke_adapter_tool(
        &self,
        adapter: &LoadedAdapter,
        tool_name: &str,
        arguments: Map<String, Value>,
    ) -> Result<Value> {
        match adapter.manifest.mode {
            AdapterMode::Declarative => {
                let tool = adapter
                    .manifest
                    .tools
                    .iter()
                    .find(|t| t.name == tool_name)
                    .ok_or_else(|| {
                        anyhow!(
                            "tool '{}' not found in declarative adapter '{}'",
                            tool_name,
                            adapter.manifest.id
                        )
                    })?;
                run_declarative_tool(tool, &arguments).await
            }
            AdapterMode::Executable => {
                let resp = self
                    .pool
                    .call(
                        adapter,
                        "tools/call",
                        Some(json!({
                            "name": tool_name,
                            "arguments": arguments,
                        })),
                    )
                    .await?;
                extract_tool_response(resp)
            }
        }
    }
}

fn find_matching_adapter<'a>(
    adapters: &'a [LoadedAdapter],
    app_id: &str,
) -> Option<&'a LoadedAdapter> {
    let needle = app_id.to_ascii_lowercase();
    adapters
        .iter()
        .find(|a| a.manifest.id.to_ascii_lowercase() == needle)
        .or_else(|| {
            adapters.iter().find(|a| {
                a.manifest
                    .match_spec
                    .app_ids
                    .iter()
                    .any(|m| m.to_ascii_lowercase() == needle)
            })
        })
}

fn parse_tools_list_response(resp: JsonRpcResponse) -> Result<Vec<ToolDefinition>> {
    if let Some(err) = resp.error {
        bail!("tools/list error {}: {}", err.code, err.message);
    }
    let result = resp.result.unwrap_or_else(|| json!({}));
    let tools_val = result
        .get("tools")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    serde_json::from_value(tools_val).context("invalid tools array in tools/list response")
}

fn parse_resource_read_response(resp: JsonRpcResponse) -> Result<Value> {
    if let Some(err) = resp.error {
        bail!("resources/read error {}: {}", err.code, err.message);
    }
    let result = resp.result.unwrap_or(Value::Null);
    if let Some(text) = result
        .get("contents")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("text"))
        .and_then(|t| t.as_str())
    {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            return Ok(parsed);
        }
        return Ok(Value::String(text.to_string()));
    }
    Ok(result)
}

fn extract_tool_response(resp: JsonRpcResponse) -> Result<Value> {
    if let Some(err) = resp.error {
        bail!("tools/call error {}: {}", err.code, err.message);
    }
    let result = resp.result.unwrap_or(Value::Null);
    if result.get("isError").and_then(|v| v.as_bool()).unwrap_or(false) {
        let msg = result
            .get("content")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .and_then(|i| i.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("tool returned error");
        bail!("{msg}");
    }
    if let Some(structured) = result.get("structuredContent") {
        return Ok(structured.clone());
    }
    if let Some(text) = result
        .get("content")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("text"))
        .and_then(|t| t.as_str())
    {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            return Ok(parsed);
        }
        return Ok(Value::String(text.to_string()));
    }
    Ok(result)
}
