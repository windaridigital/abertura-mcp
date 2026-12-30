#!/usr/bin/env bash
set -euo pipefail

# Abertura local installer
# Builds release binaries, installs `abertura` and `aberturad` into ~/.local/bin,
# installs default adapters + Python SDK into ~/.local/share/abertura/,
# and writes a starter ~/.config/abertura/policy.toml if none exists.

ROOT="$(cd "$(dirname "$0")" && pwd)"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/abertura"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/abertura"

echo "==> Building Abertura release binaries..."
cargo build --release --manifest-path "$ROOT/Cargo.toml" --workspace

echo "==> Installing binaries to $BIN_DIR..."
mkdir -p "$BIN_DIR"
install -m 0755 "$ROOT/target/release/abertura" "$BIN_DIR/abertura"
install -m 0755 "$ROOT/target/release/aberturad" "$BIN_DIR/aberturad"

echo "==> Installing default adapters & Python SDK to $DATA_DIR..."
mkdir -p "$DATA_DIR/adapters" "$DATA_DIR/sdk"
chmod 0755 "$DATA_DIR" "$DATA_DIR/adapters" "$DATA_DIR/sdk"
install -m 0644 "$ROOT/sdks/python/abertura_sdk.py" "$DATA_DIR/sdk/abertura_sdk.py"

for adapter_dir in "$ROOT"/adapters/*; do
  [ -d "$adapter_dir" ] || continue
  id="$(basename "$adapter_dir")"
  "$BIN_DIR/abertura" install "$id" --from "$ROOT/adapters"
done

if [ ! -f "$CONFIG_DIR/policy.toml" ]; then
  echo "==> Writing default security policy to $CONFIG_DIR/policy.toml..."
  mkdir -p "$CONFIG_DIR"
  cat > "$CONFIG_DIR/policy.toml" <<'EOF'
# Abertura Security & Consent Policy
default_read_only = "allow"
default_mutating = "allow"
default_destructive = "deny"

denylist_apps = [
  "org.keepassxc.KeePassXC",
  "keepassxc",
  "bitwarden",
  "1password",
  "pinentry",
  "polkit-gnome-authentication-agent-1",
  "hyprpolkitagent",
]
EOF
  chmod 0644 "$CONFIG_DIR/policy.toml"
fi

echo ""
echo "Abertura installed!"
echo "  Check your desktop:  abertura ls"
echo "  Connect an AI agent: abertura connect"
