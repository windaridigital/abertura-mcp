use crate::mcp::{ToolAnnotations, ToolDefinition};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SPEC_VERSION: &str = "0.1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceDescriptor {
    pub spec_version: String,
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_file: Option<String>,
    pub name: String,
    pub pid: u32,
    pub socket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_file: Option<String>,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub window_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
}

impl InstanceDescriptor {
    pub fn instance_id(&self) -> String {
        format!("{}.{}", self.app_id, self.pid)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdapterMode {
    Declarative,
    Executable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MatchSpec {
    #[serde(default)]
    pub always: bool,
    #[serde(default)]
    pub app_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dbus_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_var: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_in_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecSpec {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout_secs: u64,
    #[serde(default = "default_request_timeout")]
    pub request_timeout_ms: u64,
}

fn default_idle_timeout() -> u64 {
    120
}

fn default_request_timeout() -> u64 {
    5000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclarativeOutput {
    Text,
    Json,
}

impl Default for DeclarativeOutput {
    fn default() -> Self {
        Self::Text
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeclarativeExec {
    pub argv: Vec<String>,
    #[serde(default)]
    pub output: DeclarativeOutput,
    #[serde(default = "default_decl_timeout")]
    pub timeout_ms: u64,
}

fn default_decl_timeout() -> u64 {
    3000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarativeTool {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub annotations: Option<ToolAnnotations>,
    pub input_schema: Value,
    pub exec: DeclarativeExec,
}

impl DeclarativeTool {
    pub fn to_mcp_tool(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            description: self.description.clone(),
            input_schema: self.input_schema.clone(),
            annotations: self.annotations.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterManifest {
    pub spec_version: String,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub version: String,
    pub tier: u8,
    pub mode: AdapterMode,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, rename = "match")]
    pub match_spec: MatchSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<ExecSpec>,
    #[serde(default)]
    pub tools: Vec<DeclarativeTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tool: Option<String>,
}

impl AdapterManifest {
    pub fn validate(&self) -> Result<()> {
        if self.spec_version != SPEC_VERSION {
            bail!(
                "unsupported spec_version '{}' (expected '{}')",
                self.spec_version,
                SPEC_VERSION
            );
        }
        if !is_valid_id(&self.id) {
            bail!(
                "invalid adapter id '{}' (must match ^[a-z0-9][a-z0-9-]*$)",
                self.id
            );
        }
        if self.name.trim().is_empty() {
            bail!("adapter name must not be empty");
        }
        if !is_valid_semver(&self.version) {
            bail!("invalid semver version '{}'", self.version);
        }
        if self.tier != 2 && self.tier != 3 {
            bail!("adapter tier must be 2 or 3, got {}", self.tier);
        }
        for trait_id in &self.traits {
            if !is_valid_trait_id(trait_id) {
                bail!("invalid trait id '{}'", trait_id);
            }
        }
        match self.mode {
            AdapterMode::Executable => {
                let Some(exec) = &self.exec else {
                    bail!("executable adapter '{}' requires an 'exec' section", self.id);
                };
                if exec.command.trim().is_empty() {
                    bail!("executable adapter '{}' has empty exec.command", self.id);
                }
            }
            AdapterMode::Declarative => {
                if self.tools.is_empty() {
                    bail!(
                        "declarative adapter '{}' must define at least one tool",
                        self.id
                    );
                }
                for tool in &self.tools {
                    if !is_valid_tool_name(&tool.name) {
                        bail!("invalid tool name '{}' in adapter '{}'", tool.name, self.id);
                    }
                    if tool.exec.argv.is_empty() {
                        bail!(
                            "tool '{}' in adapter '{}' has empty exec.argv",
                            tool.name,
                            self.id
                        );
                    }
                    for arg in &tool.exec.argv {
                        for placeholder in extract_placeholders(arg) {
                            let has_prop = tool
                                .input_schema
                                .get("properties")
                                .and_then(|p| p.as_object())
                                .map(|m| m.contains_key(&placeholder))
                                .unwrap_or(false);
                            if !has_prop {
                                bail!(
                                    "tool '{}' references placeholder '{{{}}}' not declared in inputSchema.properties",
                                    tool.name,
                                    placeholder
                                );
                            }
                        }
                    }
                }
                if let Some(ctx_tool) = &self.context_tool {
                    if !self.tools.iter().any(|t| &t.name == ctx_tool) {
                        bail!(
                            "context_tool '{}' not found in declarative tools of '{}'",
                            ctx_tool,
                            self.id
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct TraitContract {
    pub id: &'static str,
    pub required_tools: &'static [&'static str],
    pub required_resources: &'static [&'static str],
}

pub const STANDARD_TRAITS: &[TraitContract] = &[
    TraitContract {
        id: "org.abertura.trait.context.v1",
        required_tools: &[],
        required_resources: &["abertura://context"],
    },
    TraitContract {
        id: "org.abertura.trait.window.v1",
        required_tools: &["list_windows", "get_focused_window", "focus_window"],
        required_resources: &[],
    },
    TraitContract {
        id: "org.abertura.trait.navigator.v1",
        required_tools: &["get_location", "navigate", "list_items", "get_selection"],
        required_resources: &[],
    },
    TraitContract {
        id: "org.abertura.trait.document.v1",
        required_tools: &["get_content", "insert_text"],
        required_resources: &[],
    },
    TraitContract {
        id: "org.abertura.trait.media.v1",
        required_tools: &["get_now_playing", "play", "pause", "toggle"],
        required_resources: &[],
    },
    TraitContract {
        id: "org.abertura.trait.terminal.v1",
        required_tools: &["list_tabs"],
        required_resources: &[],
    },
    TraitContract {
        id: "org.abertura.trait.ui.v1",
        required_tools: &["ui_snapshot", "ui_trigger", "ui_set_text", "ui_send_keys", "ui_scroll"],
        required_resources: &[],
    },
];

pub fn trait_contract(id: &str) -> Option<&'static TraitContract> {
    STANDARD_TRAITS.iter().find(|t| t.id == id)
}

pub fn is_valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn is_valid_tool_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub fn is_valid_semver(version: &str) -> bool {
    let base = version.split('-').next().unwrap_or("");
    let parts: Vec<&str> = base.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

pub fn is_valid_trait_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("org.abertura.trait.") else {
        return false;
    };
    let Some((name, ver)) = rest.rsplit_once(".v") else {
        return false;
    };
    is_valid_id(name) && !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit())
}

pub fn extract_placeholders(template: &str) -> Vec<String> {
    let mut result = Vec::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(end_offset) = template[i + 1..].find('}') {
                let key = &template[i + 1..i + 1 + end_offset];
                if !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    result.push(key.to_string());
                }
                i += end_offset + 2;
                continue;
            }
        }
        i += 1;
    }
    result
}
