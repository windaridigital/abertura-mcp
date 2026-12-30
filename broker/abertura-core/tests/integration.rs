use abertura_core::broker::{BrokerConfig, BrokerEngine};
use abertura_core::discovery::discover_instances;
use abertura_core::manifest::InstanceDescriptor;
use abertura_core::mcp::{JsonRpcRequest, JsonRpcResponse};
use abertura_core::policy::{PolicyConfig, PolicyDecision};
use serde_json::{json, Map};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

#[tokio::test]
async fn tier1_live_instance_discovery_context_call_and_policy() {
    let tmp = TempDir::new().unwrap();
    let instances_dir = tmp.path().join("instances");
    let adapters_dir = tmp.path().join("adapters");
    fs::create_dir_all(&instances_dir).unwrap();
    fs::create_dir_all(&adapters_dir).unwrap();

    let sock_path = instances_dir.join("mockapp.99999.sock");
    let lock_path = instances_dir.join("mockapp.99999.lock");
    let desc_path = instances_dir.join("mockapp.99999.json");

    // Hold flock as a live native app would
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    assert_eq!(
        unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );

    let listener = UnixListener::bind(&sock_path).unwrap();
    let server_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: JsonRpcRequest = serde_json::from_str(&line).unwrap();
                    let id = req.id.unwrap();
                    let resp = match req.method.as_str() {
                        "tools/list" => JsonRpcResponse::ok(
                            id,
                            json!({
                                "tools": [
                                    {
                                        "name": "get_location",
                                        "description": "Current path",
                                        "inputSchema": {"type": "object", "properties": {}},
                                        "annotations": {"readOnlyHint": true, "destructiveHint": false}
                                    },
                                    {
                                        "name": "wipe_all",
                                        "description": "Destructive action",
                                        "inputSchema": {"type": "object", "properties": {}},
                                        "annotations": {"readOnlyHint": false, "destructiveHint": true}
                                    }
                                ]
                            }),
                        ),
                        "resources/read" => JsonRpcResponse::ok(
                            id,
                            json!({
                                "contents": [{
                                    "uri": "abertura://context",
                                    "mimeType": "application/json",
                                    "text": "{\"location\":\"/home/test/Documents\"}"
                                }]
                            }),
                        ),
                        "tools/call" => JsonRpcResponse::ok(
                            id,
                            json!({
                                "content": [{"type": "text", "text": "{\"location\":\"/home/test/Documents\"}"}],
                                "structuredContent": {"location": "/home/test/Documents"},
                                "isError": false
                            }),
                        ),
                        _ => JsonRpcResponse::err(id, -32601, "not found"),
                    };
                    let mut out = serde_json::to_string(&resp).unwrap();
                    out.push('\n');
                    let _ = w.write_all(out.as_bytes()).await;
                    let _ = w.flush().await;
                }
            });
        }
    });

    let desc = InstanceDescriptor {
        spec_version: "0.1".to_string(),
        app_id: "mockapp".to_string(),
        desktop_file: Some("mockapp.desktop".to_string()),
        name: "Mock App".to_string(),
        pid: std::process::id(),
        socket: sock_path.to_string_lossy().to_string(),
        lock_file: Some(lock_path.to_string_lossy().to_string()),
        traits: vec!["org.abertura.trait.context.v1".to_string()],
        window_ids: vec![],
        started_at: None,
    };
    fs::write(&desc_path, serde_json::to_string_pretty(&desc).unwrap()).unwrap();

    let engine = BrokerEngine::new(BrokerConfig {
        instances_dir: instances_dir.clone(),
        adapter_dirs: vec![adapters_dir],
        policy: PolicyConfig::default(),
    });

    // 1. Live instance discovered
    let live = engine.live_instances();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].app_id, "mockapp");

    // 2. Context read without screenshots
    let ctx = engine.get_context(Some("mockapp")).await.unwrap();
    assert_eq!(ctx["tier"], 1);
    assert_eq!(ctx["context"]["location"], "/home/test/Documents");

    // 3. Read-only tool allowed
    let res = engine
        .call_tool("mockapp", "get_location", Map::new(), None)
        .await
        .unwrap();
    assert_eq!(res["location"], "/home/test/Documents");

    // 4. Destructive tool blocked by default policy
    let err = engine
        .call_tool("mockapp", "wipe_all", Map::new(), None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("policy denied"));

    // 5. Release flock (simulate crash) -> broker prunes stale instance
    unsafe {
        libc::flock(lock_file.as_raw_fd(), libc::LOCK_UN);
    }
    drop(lock_file);
    let after_crash = discover_instances(&instances_dir, true);
    assert!(after_crash.is_empty());
    assert!(!desc_path.exists());

    server_task.abort();
}

#[tokio::test]
async fn declarative_adapter_runs_safely_without_shell_injection() {
    let tmp = TempDir::new().unwrap();
    let adapters_dir = tmp.path().join("adapters");
    let app_dir = adapters_dir.join("echoapp");
    fs::create_dir_all(&app_dir).unwrap();
    fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o755)).unwrap();

    let manifest = json!({
        "spec_version": "0.1",
        "id": "echoapp",
        "name": "Echo Declarative",
        "version": "0.1.0",
        "tier": 2,
        "mode": "declarative",
        "traits": [],
        "capabilities": ["exec"],
        "tools": [
            {
                "name": "say",
                "description": "Echo input safely",
                "annotations": { "readOnlyHint": true, "destructiveHint": false },
                "inputSchema": {
                    "type": "object",
                    "required": ["msg"],
                    "properties": { "msg": { "type": "string" } }
                },
                "exec": {
                    "argv": ["printf", "%s", "{msg}"],
                    "output": "text",
                    "timeout_ms": 2000
                }
            }
        ]
    });
    let manifest_path = app_dir.join("manifest.json");
    fs::write(&manifest_path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644)).unwrap();

    let engine = BrokerEngine::new(BrokerConfig {
        instances_dir: PathBuf::from(tmp.path().join("instances")),
        adapter_dirs: vec![adapters_dir],
        policy: PolicyConfig::default(),
    });

    // Shell metacharacters must be treated literally, never interpreted by /bin/sh
    let mut args = Map::new();
    args.insert("msg".to_string(), json!("hello; $(touch /tmp/should_not_exist)"));
    let res = engine.call_tool("echoapp", "say", args, None).await.unwrap();
    assert_eq!(res, json!("hello; $(touch /tmp/should_not_exist)"));
}

#[test]
fn policy_denylists_password_managers_by_default() {
    let policy = PolicyConfig::default();
    assert!(policy.is_app_denied("keepassxc"));
    assert!(policy.is_app_denied("Bitwarden"));
    assert_eq!(policy.evaluate("keepassxc", None), PolicyDecision::Deny);
    assert_eq!(policy.evaluate("folio", None), PolicyDecision::Allow);
}

#[tokio::test]
async fn tier1_cold_start_launches_closed_app_in_one_call() {
    let tmp = TempDir::new().unwrap();
    let instances_dir = tmp.path().join("instances");
    let adapters_dir = tmp.path().join("adapters");
    let launcher_dir = adapters_dir.join("launcher");
    fs::create_dir_all(&instances_dir).unwrap();
    fs::create_dir_all(&launcher_dir).unwrap();
    fs::set_permissions(&launcher_dir, fs::Permissions::from_mode(0o755)).unwrap();

    // Helper script simulating a Tier-1 app that registers 150ms after launch
    let app_script = tmp.path().join("mock_cold_app.py");
    let script_body = format!(
        r#"#!/usr/bin/env python3
import json, os, socket, time
inst_dir = {inst_dir:?}
pid = os.getpid()
sock_path = os.path.join(inst_dir, f"coldapp.{{pid}}.sock")
desc_path = os.path.join(inst_dir, f"coldapp.{{pid}}.json")
time.sleep(0.15)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
srv.listen(4)
with open(desc_path, "w") as f:
    json.dump({{
        "spec_version": "0.1",
        "app_id": "coldapp",
        "name": "Cold App",
        "pid": pid,
        "socket": sock_path,
        "traits": []
    }}, f)
for _ in range(2):
    conn, _ = srv.accept()
    data = conn.recv(4096).decode().strip()
    req = json.loads(data)
    if req["method"] == "tools/list":
        resp = {{"jsonrpc":"2.0","id":req["id"],"result":{{"tools":[{{"name":"ping","description":"Ping","inputSchema":{{"type":"object","properties":{{}}}},"annotations":{{"readOnlyHint":True,"destructiveHint":False}}}}]}}}}
    else:
        resp = {{"jsonrpc":"2.0","id":req["id"],"result":{{"content":[{{"type":"text","text":'{{"pong":true}}'}}],"structuredContent":{{"pong":True}},"isError":False}}}}
    conn.sendall((json.dumps(resp) + "\n").encode())
    conn.close()
srv.close()
"#,
        inst_dir = instances_dir.to_string_lossy()
    );
    fs::write(&app_script, script_body).unwrap();
    fs::set_permissions(&app_script, fs::Permissions::from_mode(0o755)).unwrap();

    // Fake declarative launcher that spawns mock_cold_app.py in background
    let spawn_helper = launcher_dir.join("launch.py");
    let spawn_body = format!(
        r#"#!/usr/bin/env python3
import subprocess, sys
if len(sys.argv) < 2 or sys.argv[1] != "coldapp":
    sys.exit(1)
subprocess.Popen(["python3", {app_script:?}], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
print('{{"ok": true}}')
"#,
        app_script = app_script.to_string_lossy()
    );
    fs::write(&spawn_helper, spawn_body).unwrap();
    fs::set_permissions(&spawn_helper, fs::Permissions::from_mode(0o755)).unwrap();

    let manifest = json!({
        "spec_version": "0.1",
        "id": "launcher",
        "name": "Test Launcher",
        "version": "0.1.0",
        "tier": 2,
        "mode": "declarative",
        "traits": [],
        "capabilities": ["exec"],
        "tools": [{
            "name": "launch_app",
            "description": "Launch app",
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
            "inputSchema": {
                "type": "object",
                "required": ["app_id"],
                "properties": { "app_id": { "type": "string" } }
            },
            "exec": {
                "argv": [spawn_helper.to_string_lossy(), "{app_id}"],
                "output": "json",
                "timeout_ms": 2000
            }
        }]
    });
    let manifest_path = launcher_dir.join("manifest.json");
    fs::write(&manifest_path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644)).unwrap();

    let engine = BrokerEngine::new(BrokerConfig {
        instances_dir,
        adapter_dirs: vec![adapters_dir],
        policy: PolicyConfig::default(),
    });

    // App is NOT running yet — single call_tool must auto-launch, wait, and execute!
    let res = engine
        .call_tool("coldapp", "ping", Map::new(), None)
        .await
        .unwrap();
    assert_eq!(res, json!({"pong": true}));
}
