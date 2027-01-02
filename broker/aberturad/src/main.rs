use abertura_core::broker::{BrokerConfig, BrokerEngine};
use abertura_core::mcp::{
    text_tool_result, JsonRpcRequest, JsonRpcResponse, ResourceDefinition, ToolAnnotations,
    ToolDefinition, PROTOCOL_VERSION, SUPPORTED_VERSIONS,
};
use anyhow::Result;
use clap::Parser;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

#[derive(Parser, Debug)]
#[command(name = "aberturad", version, about = "Abertura Desktop MCP Broker Daemon")]
struct Cli {
    /// Serve MCP JSON-RPC 2.0 over stdio (default)
    #[arg(long, default_value_t = true)]
    stdio: bool,

    /// Optional Unix Domain Socket path to serve instead of stdio
    #[arg(long)]
    socket: Option<PathBuf>,
}

fn core_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "desktop_list_apps".to_string(),
            description: "List live Abertura-native desktop apps, installed adapters, traits, tiers, and currently focused window without screenshots.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            annotations: Some(ToolAnnotations {
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
            }),
        },
        ToolDefinition {
            name: "desktop_get_context".to_string(),
            description: "Read structured semantic context of the currently focused desktop app (or a specific app_id) with zero screenshots.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app_id": {
                        "type": "string",
                        "description": "Optional app_id; omit to inspect the currently focused app."
                    }
                }
            }),
            annotations: Some(ToolAnnotations {
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
            }),
        },
        ToolDefinition {
            name: "desktop_list_tools".to_string(),
            description: "Inspect the available semantic tools and input schemas for a desktop app or adapter.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["app_id"],
                "properties": {
                    "app_id": { "type": "string", "description": "Target app or adapter ID" },
                    "query": { "type": "string", "description": "Optional search filter for tool names/descriptions" }
                }
            }),
            annotations: Some(ToolAnnotations {
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
            }),
        },
        ToolDefinition {
            name: "desktop_call".to_string(),
            description: "Invoke a semantic tool on a live desktop app or adapter (enforcing ~/.config/abertura/policy.toml).".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["app_id", "tool"],
                "properties": {
                    "app_id": { "type": "string", "description": "Target app or adapter ID" },
                    "tool": { "type": "string", "description": "Tool name from desktop_list_tools" },
                    "arguments": { "type": "object", "description": "Tool arguments object" },
                    "instance_id": { "type": "string", "description": "Optional specific live instance_id (<app_id>.<pid>)" },
                    "confirmed": { "type": "boolean", "description": "Set true only after explicit user confirmation for tools whose policy is 'confirm'" }
                }
            }),
            annotations: Some(ToolAnnotations {
                read_only_hint: Some(false),
                destructive_hint: Some(false),
                idempotent_hint: Some(false),
                open_world_hint: Some(false),
            }),
        },
        ToolDefinition {
            name: "desktop_mount_app".to_string(),
            description: "Promote an app's tools into the top-level MCP tool list (<app_id>__<tool>) and emit notifications/tools/list_changed.".to_string(),
            input_schema: json!({
                "type": "object",
                "required": ["app_id"],
                "properties": {
                    "app_id": { "type": "string", "description": "App or adapter ID to mount" }
                }
            }),
            annotations: Some(ToolAnnotations {
                read_only_hint: Some(true),
                destructive_hint: Some(false),
                idempotent_hint: Some(true),
                open_world_hint: Some(false),
            }),
        },
    ]
}

fn core_resources() -> Vec<ResourceDefinition> {
    vec![
        ResourceDefinition {
            uri: "abertura://apps".to_string(),
            name: "Desktop Apps".to_string(),
            description: Some("Live list of desktop apps, adapters, and focused window".to_string()),
            mime_type: Some("application/json".to_string()),
        },
        ResourceDefinition {
            uri: "abertura://context".to_string(),
            name: "Focused App Context".to_string(),
            description: Some("Structured semantic context of the active desktop app".to_string()),
            mime_type: Some("application/json".to_string()),
        },
    ]
}

struct HandleOutcome {
    response: Option<JsonRpcResponse>,
    emit_tools_changed: bool,
    subscribe_context: Option<bool>,
}

async fn handle_request(engine: &BrokerEngine, req: JsonRpcRequest) -> HandleOutcome {
    let Some(id) = req.id else {
        // Notifications receive no JSON-RPC response
        return HandleOutcome {
            response: None,
            emit_tools_changed: false,
            subscribe_context: None,
        };
    };

    let params = req.params.unwrap_or_else(|| json!({}));

    match req.method.as_str() {
        "initialize" => {
            let result = json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": true },
                    "resources": { "subscribe": true }
                },
                "serverInfo": {
                    "name": "aberturad",
                    "version": env!("CARGO_PKG_VERSION")
                }
            });
            HandleOutcome {
                response: Some(JsonRpcResponse::ok(id, result)),
                emit_tools_changed: false,
                subscribe_context: None,
            }
        }
        "server/discover" => {
            let result = json!({
                "resultType": "complete",
                "supportedVersions": SUPPORTED_VERSIONS,
                "capabilities": {
                    "tools": { "listChanged": true },
                    "resources": { "subscribe": true }
                },
                "_meta": {
                    "io.modelcontextprotocol/serverInfo": {
                        "name": "aberturad",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            });
            HandleOutcome {
                response: Some(JsonRpcResponse::ok(id, result)),
                emit_tools_changed: false,
                subscribe_context: None,
            }
        }
        "ping" => HandleOutcome {
            response: Some(JsonRpcResponse::ok(id, json!({}))),
            emit_tools_changed: false,
            subscribe_context: None,
        },
        "tools/list" => {
            let mut tools = core_tools();
            tools.extend(engine.mounted_tools().await);
            if let Some(q) = params
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                let needle = q.to_ascii_lowercase();
                tools.retain(|t| {
                    t.name.to_ascii_lowercase().contains(&needle)
                        || t.description.to_ascii_lowercase().contains(&needle)
                });
            }
            HandleOutcome {
                response: Some(JsonRpcResponse::ok(id, json!({ "tools": tools }))),
                emit_tools_changed: false,
                subscribe_context: None,
            }
        }
        "resources/list" => HandleOutcome {
            response: Some(JsonRpcResponse::ok(
                id,
                json!({ "resources": core_resources() }),
            )),
            emit_tools_changed: false,
            subscribe_context: None,
        },
        "resources/subscribe" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            if uri == "abertura://context" {
                HandleOutcome {
                    response: Some(JsonRpcResponse::ok(id, json!({}))),
                    emit_tools_changed: false,
                    subscribe_context: Some(true),
                }
            } else {
                HandleOutcome {
                    response: Some(JsonRpcResponse::err(
                        id,
                        -32602,
                        format!("unknown subscribable resource uri '{uri}'"),
                    )),
                    emit_tools_changed: false,
                    subscribe_context: None,
                }
            }
        }
        "resources/unsubscribe" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            HandleOutcome {
                response: Some(JsonRpcResponse::ok(id, json!({}))),
                emit_tools_changed: false,
                subscribe_context: if uri == "abertura://context" {
                    Some(false)
                } else {
                    None
                },
            }
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            let content = match uri {
                "abertura://apps" => Ok(engine.list_apps().await),
                "abertura://context" => engine.get_context(None).await,
                other => Err(anyhow::anyhow!("unknown resource uri '{}'", other)),
            };
            match content {
                Ok(val) => {
                    let text = serde_json::to_string(&val).unwrap_or_else(|_| val.to_string());
                    HandleOutcome {
                        response: Some(JsonRpcResponse::ok(
                            id,
                            json!({
                                "contents": [{
                                    "uri": uri,
                                    "mimeType": "application/json",
                                    "text": text
                                }]
                            }),
                        )),
                        emit_tools_changed: false,
                        subscribe_context: None,
                    }
                }
                Err(err) => HandleOutcome {
                    response: Some(JsonRpcResponse::err(id, -32602, err.to_string())),
                    emit_tools_changed: false,
                    subscribe_context: None,
                },
            }
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = params
                .get("arguments")
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_default();

            let mut emit_changed = false;
            let outcome: Result<Value> = match name {
                "desktop_list_apps" => Ok(engine.list_apps().await),
                "desktop_get_context" => {
                    let app_id = args.get("app_id").and_then(|v| v.as_str());
                    engine.get_context(app_id).await
                }
                "desktop_list_tools" => {
                    let app_id = args
                        .get("app_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let query = args.get("query").and_then(|v| v.as_str());
                    engine
                        .list_tools(app_id, query)
                        .await
                        .map(|tools| json!({ "app_id": app_id, "tools": tools }))
                }
                "desktop_call" => {
                    let app_id = args
                        .get("app_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let tool = args.get("tool").and_then(|v| v.as_str()).unwrap_or("");
                    let instance_id = args.get("instance_id").and_then(|v| v.as_str());
                    let confirmed = args
                        .get("confirmed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let tool_args = args
                        .get("arguments")
                        .and_then(|v| v.as_object())
                        .cloned()
                        .unwrap_or_else(Map::new);
                    engine
                        .call_tool_confirmed(app_id, tool, tool_args, instance_id, confirmed)
                        .await
                }
                "desktop_mount_app" => {
                    let app_id = args
                        .get("app_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    match engine.mount_app(app_id).await {
                        Ok(tools) => {
                            emit_changed = true;
                            Ok(json!({
                                "mounted": app_id,
                                "tool_count": tools.len(),
                                "tools": tools.iter().map(|t| format!("{app_id}__{}", t.name)).collect::<Vec<_>>()
                            }))
                        }
                        Err(e) => Err(e),
                    }
                }
                mounted if mounted.contains("__") => {
                    if let Some((app_id, tool)) = mounted.split_once("__") {
                        engine.call_tool(app_id, tool, args, None).await
                    } else {
                        Err(anyhow::anyhow!("unknown tool '{}'", name))
                    }
                }
                other => Err(anyhow::anyhow!("unknown tool '{}'", other)),
            };

            let resp = match outcome {
                Ok(val) => JsonRpcResponse::ok(id, text_tool_result(&val, false)),
                Err(err) => {
                    JsonRpcResponse::ok(id, text_tool_result(&json!({ "error": err.to_string() }), true))
                }
            };
            HandleOutcome {
                response: Some(resp),
                emit_tools_changed: emit_changed,
                subscribe_context: None,
            }
        }
        other => HandleOutcome {
            response: Some(JsonRpcResponse::err(
                id,
                -32601,
                format!("method not found: {other}"),
            )),
            emit_tools_changed: false,
            subscribe_context: None,
        },
    }
}

fn spawn_context_forwarder(
    engine: BrokerEngine,
    tx: mpsc::UnboundedSender<String>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut active: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            if tx.is_closed() {
                break;
            }
            active.retain(|_, handle| !handle.is_finished());
            for inst in engine.live_instances() {
                let key = inst.instance_id();
                if active.contains_key(&key) {
                    continue;
                }
                let sock_path = PathBuf::from(&inst.socket);
                let out_tx = tx.clone();
                let handle = tokio::spawn(async move {
                    let Ok(stream) = UnixStream::connect(&sock_path).await else {
                        return;
                    };
                    let (r, mut w) = stream.into_split();
                    let sub = JsonRpcRequest::new(
                        1,
                        "resources/subscribe",
                        Some(json!({ "uri": "abertura://context" })),
                    );
                    let Ok(mut payload) = serde_json::to_string(&sub) else {
                        return;
                    };
                    payload.push('\n');
                    if w.write_all(payload.as_bytes()).await.is_err() || w.flush().await.is_err() {
                        return;
                    }
                    let mut lines = BufReader::new(r).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                            if val.get("method").and_then(|v| v.as_str())
                                == Some("notifications/resources/updated")
                            {
                                if out_tx.send(trimmed.to_string()).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
                active.insert(key, handle);
            }
        }
        for (_, h) in active {
            h.abort();
        }
    })
}

async fn serve_stream<R, W>(engine: BrokerEngine, reader: R, mut writer: W) -> Result<()>
where
    R: io::AsyncRead + Unpin,
    W: io::AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer_task = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if writer.write_all(line.as_bytes()).await.is_err()
                || writer.flush().await.is_err()
            {
                break;
            }
        }
    });

    let mut sub_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let resp = JsonRpcResponse::err(Value::Null, -32700, format!("parse error: {err}"));
                let _ = tx.send(serde_json::to_string(&resp)?);
                continue;
            }
        };

        let outcome = handle_request(&engine, req).await;
        if let Some(resp) = outcome.response {
            let _ = tx.send(serde_json::to_string(&resp)?);
        }
        if outcome.emit_tools_changed {
            let notif = JsonRpcRequest::notification("notifications/tools/list_changed", None);
            let _ = tx.send(serde_json::to_string(&notif)?);
        }
        if let Some(want_sub) = outcome.subscribe_context {
            if want_sub {
                if sub_task.is_none() {
                    sub_task = Some(spawn_context_forwarder(engine.clone(), tx.clone()));
                }
            } else if let Some(h) = sub_task.take() {
                h.abort();
            }
        }
    }

    if let Some(h) = sub_task.take() {
        h.abort();
    }
    drop(tx);
    let _ = writer_task.await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let engine = BrokerEngine::new(BrokerConfig::default());

    // Background idle-adapter reaper (zero idle RAM at scale)
    let reaper_pool = engine.pool();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            interval.tick().await;
            let _ = reaper_pool.reap_idle().await;
        }
    });

    if let Some(sock_path) = cli.socket {
        if sock_path.exists() {
            let _ = std::fs::remove_file(&sock_path);
        }
        let listener = UnixListener::bind(&sock_path)?;
        eprintln!("aberturad: listening on {}", sock_path.display());
        loop {
            let (stream, _) = listener.accept().await?;
            let eng = engine.clone();
            tokio::spawn(async move {
                let (r, w) = stream.into_split();
                if let Err(err) = serve_stream(eng, r, w).await {
                    eprintln!("aberturad: client error: {err}");
                }
            });
        }
    } else {
        let res = serve_stream(engine.clone(), io::stdin(), io::stdout()).await;
        engine.pool().shutdown_all().await;
        res
    }
}
