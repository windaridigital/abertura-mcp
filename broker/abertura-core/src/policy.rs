use crate::mcp::ToolAnnotations;
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicyDecision {
    Allow,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppPolicyOverride {
    pub read_only: Option<PolicyDecision>,
    pub mutating: Option<PolicyDecision>,
    pub destructive: Option<PolicyDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyConfig {
    #[serde(default = "default_allow")]
    pub default_read_only: PolicyDecision,
    #[serde(default = "default_allow")]
    pub default_mutating: PolicyDecision,
    #[serde(default = "default_deny")]
    pub default_destructive: PolicyDecision,
    #[serde(default = "default_true")]
    pub auto_launch: bool,
    #[serde(default = "default_denylist")]
    pub denylist_apps: Vec<String>,
    #[serde(default)]
    pub apps: HashMap<String, AppPolicyOverride>,
}

fn default_allow() -> PolicyDecision {
    PolicyDecision::Allow
}

fn default_deny() -> PolicyDecision {
    PolicyDecision::Deny
}

fn default_true() -> bool {
    true
}

fn default_denylist() -> Vec<String> {
    vec![
        "org.keepassxc.KeePassXC".to_string(),
        "keepassxc".to_string(),
        "bitwarden".to_string(),
        "1password".to_string(),
        "pinentry".to_string(),
        "polkit-gnome-authentication-agent-1".to_string(),
        "hyprpolkitagent".to_string(),
    ]
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            default_read_only: default_allow(),
            default_mutating: default_allow(),
            default_destructive: default_deny(),
            auto_launch: true,
            denylist_apps: default_denylist(),
            apps: HashMap::new(),
        }
    }
}

impl PolicyConfig {
    pub fn load_default() -> Self {
        let path = paths::policy_path();
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_else(|err| {
            eprintln!(
                "abertura: warning: failed to parse {}: {err}; using defaults",
                path.display()
            );
            Self::default()
        })
    }

    pub fn is_app_denied(&self, app_id: &str) -> bool {
        let needle = app_id.to_ascii_lowercase();
        self.denylist_apps
            .iter()
            .any(|entry| entry.to_ascii_lowercase() == needle)
    }

    pub fn evaluate(
        &self,
        app_id: &str,
        annotations: Option<&ToolAnnotations>,
    ) -> PolicyDecision {
        if self.is_app_denied(app_id) {
            return PolicyDecision::Deny;
        }
        let app_override = self.apps.get(app_id);

        let is_destructive = annotations
            .and_then(|a| a.destructive_hint)
            .unwrap_or(false);
        let is_read_only = annotations
            .and_then(|a| a.read_only_hint)
            .unwrap_or(false);

        if is_destructive {
            return app_override
                .and_then(|o| o.destructive)
                .unwrap_or(self.default_destructive);
        }
        if is_read_only {
            return app_override
                .and_then(|o| o.read_only)
                .unwrap_or(self.default_read_only);
        }
        app_override
            .and_then(|o| o.mutating)
            .unwrap_or(self.default_mutating)
    }
}
