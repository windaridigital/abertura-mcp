use crate::manifest::{
    extract_placeholders, DeclarativeOutput, DeclarativeTool, InstanceDescriptor,
};
use crate::mcp::{JsonRpcRequest, JsonRpcResponse};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{Map, Value};
use std::fs::OpenOptions;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::Command;
use tokio::time::timeout;

/// Checks whether a live instance descriptor still corresponds to an active process.
pub fn is_instance_alive(desc: &InstanceDescriptor) -> bool {
    if !Path::new(&desc.socket).exists() {
        return false;
    }

    // Check PID existence via kill(pid, 0)
    let pid_alive = unsafe { libc::kill(desc.pid as libc::pid_t, 0) == 0 }
        || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if !pid_alive {
        return false;
    }

    // If a flock lock_file is advertised, verify it is still exclusively locked by the app.
    if let Some(lock_path) = &desc.lock_file {
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(lock_path) {
            let res = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if res == 0 {
                // We acquired the lock, which means the owning process already released it (dead).
                let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
                return false;
            }
        }
    }

    true
}

/// Sends a single JSON-RPC 2.0 request over a Unix Domain Socket and reads the response line.
pub async fn call_unix_socket(
    socket_path: &Path,
    request: &JsonRpcRequest,
    req_timeout: Duration,
) -> Result<JsonRpcResponse> {
    timeout(req_timeout, async {
        let stream = UnixStream::connect(socket_path)
            .await
            .with_context(|| format!("failed to connect to {}", socket_path.display()))?;
        let (reader, mut writer) = stream.into_split();

        let mut payload = serde_json::to_string(request)?;
        payload.push('\n');
        writer.write_all(payload.as_bytes()).await?;
        writer.flush().await?;

        let mut lines = BufReader::new(reader).lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let resp: JsonRpcResponse = serde_json::from_str(&line)
                .with_context(|| format!("invalid JSON-RPC response from {}", socket_path.display()))?;
            return Ok(resp);
        }
        bail!("connection closed before response from {}", socket_path.display())
    })
    .await
    .map_err(|_| anyhow!("request timed out talking to {}", socket_path.display()))?
}

/// Safely executes a declarative adapter tool without ever invoking a shell (`/bin/sh`).
/// Each `{param}` placeholder interpolates strictly within a single argv element.
pub async fn run_declarative_tool(
    tool: &DeclarativeTool,
    arguments: &Map<String, Value>,
) -> Result<Value> {
    let mut rendered_argv = Vec::with_capacity(tool.exec.argv.len());

    for template in &tool.exec.argv {
        let placeholders = extract_placeholders(template);
        let mut rendered = template.clone();
        for key in placeholders {
            let Some(val) = arguments.get(&key) else {
                bail!("missing required argument '{}' for tool '{}'", key, tool.name);
            };
            let str_val = match val {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                other => bail!(
                    "argument '{}' for declarative tool '{}' must be string/number/bool, got {}",
                    key,
                    tool.name,
                    other
                ),
            };
            // Guard against NUL bytes in argv
            if str_val.contains('\0') {
                bail!("argument '{}' contains invalid NUL byte", key);
            }
            rendered = rendered.replace(&format!("{{{key}}}"), &str_val);
        }
        rendered_argv.push(rendered);
    }

    let (program, args) = rendered_argv
        .split_first()
        .ok_or_else(|| anyhow!("declarative tool '{}' has empty argv", tool.name))?;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let output = timeout(
        Duration::from_millis(tool.exec.timeout_ms),
        cmd.output(),
    )
    .await
    .map_err(|_| {
        anyhow!(
            "declarative tool '{}' timed out after {}ms",
            tool.name,
            tool.exec.timeout_ms
        )
    })?
    .with_context(|| format!("failed to execute '{}'", program))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "command '{}' exited with {}: {}",
            program,
            output.status,
            if stderr.is_empty() { "no stderr" } else { &stderr }
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    match tool.exec.output {
        DeclarativeOutput::Json => {
            if stdout.is_empty() {
                Ok(Value::Null)
            } else {
                serde_json::from_str(&stdout).with_context(|| {
                    format!(
                        "declarative tool '{}' expected JSON output, got: {}",
                        tool.name, stdout
                    )
                })
            }
        }
        DeclarativeOutput::Text => Ok(Value::String(stdout)),
    }
}
