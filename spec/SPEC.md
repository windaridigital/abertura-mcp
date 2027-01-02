# Abertura Specification (`v0.1`)

**Status:** Draft `v0.1`  
**Transport:** MCP JSON-RPC 2.0 (newline-delimited over Unix Domain Sockets or `stdio`)

## 1. Overview

Abertura defines a Freedesktop/XDG-native mechanism for Linux desktop applications to advertise semantic context, resources, and actions to AI agents without screenshots or video streaming.

Abertura defines three tiers of application coverage routed through a single local broker (`aberturad`):

1. **Tier 1 (Native Live Apps):** Running GUI applications open a private Unix Domain Socket in `$XDG_RUNTIME_DIR/abertura/instances/` and speak MCP JSON-RPC 2.0 directly.
2. **Tier 2 (Community Adapters):** Self-contained folders in XDG adapter directories bridge existing app IPCs (D-Bus, CLI, sockets) into MCP, either declaratively (`mode: "declarative"`) or via an out-of-process executable (`mode: "executable"`).
3. **Tier 3 (Universal Fallback):** An accessibility adapter (`atspi2`) exposes structured widget trees and actions for any remaining app that has no Tier 1 or Tier 2 backing, still without screenshots.

---

## 2. Directory Layout (XDG Base Directory Compliant)

| Purpose | Path | Precedence |
| :--- | :--- | :--- |
| Live native instances | `$XDG_RUNTIME_DIR/abertura/instances/` | Runtime only (`0700` dir, `0600` files) |
| Dev adapter override | `$ABERTURA_ADAPTERS_PATH/<id>/` | 1 (highest) |
| User-installed adapters | `$XDG_DATA_HOME/abertura/adapters/<id>/` (default `~/.local/share/abertura/adapters/<id>/`) | 2 |
| System-packaged adapters | `/usr/share/abertura/adapters/<id>/` | 3 |
| Security & consent policy | `$XDG_CONFIG_HOME/abertura/policy.toml` (default `~/.config/abertura/policy.toml`) | User config |

When an adapter with the same `id` exists in multiple directories, the highest-precedence directory wins.

---

## 3. Tier 1: Live Native Instance Protocol

A running desktop application advertises an instance by:

1. Creating `$XDG_RUNTIME_DIR/abertura/instances/` with mode `0700` if absent.
2. Binding a Unix Domain Socket at:
   ```text
   $XDG_RUNTIME_DIR/abertura/instances/<app_id>.<pid>.sock
   ```
   with permissions `0600`.
3. Opening a lock file `<app_id>.<pid>.lock` and holding an exclusive non-blocking `flock(LOCK_EX | LOCK_NB)` for the process lifetime (the kernel releases the lock automatically on crash).
4. Atomically writing (write temp + rename) an instance descriptor conforming to `spec/schemas/instance.schema.json` at:
   ```text
   $XDG_RUNTIME_DIR/abertura/instances/<app_id>.<pid>.json
   ```
5. Serving newline-delimited JSON-RPC 2.0 MCP requests on the socket, supporting at minimum:
   - `initialize` and/or `server/discover`
   - `tools/list`
   - `tools/call`
   - `resources/list` and `resources/read` (with `abertura://context` when declaring `org.abertura.trait.context.v1`)
   - Optionally `resources/subscribe` and `resources/unsubscribe` to push live `notifications/resources/updated` events without polling
6. Removing `.json`, `.sock`, and `.lock` on clean shutdown.

### Liveness & Crash Cleanup
Before trusting any descriptor in `$XDG_RUNTIME_DIR/abertura/instances/`, the broker checks whether the `.lock` file is actively locked (or whether the socket accepts connections and the PID exists). Stale descriptors from crashed apps are ignored and pruned.

### Automatic Tier-1 Cold-Start
When an agent calls `desktop_list_tools` or `desktop_call` for an `app_id` that has no live instance and no matching Tier-2 adapter, the broker MAY (when `auto_launch = true` in `policy.toml`, the default) invoke the `launcher` adapter's `launch_app` tool and poll `$XDG_RUNTIME_DIR/abertura/instances/` for up to 4 seconds until the app's Tier-1 socket registers, then execute the tool in the same request.

---

## 4. Tier 2/3: Adapter Manifest Protocol

Every adapter is a directory named `<id>` (matching `^[a-z0-9][a-z0-9-]*$`) containing `manifest.json` conforming to `spec/schemas/adapter-manifest.schema.json`.

### Permission Verification (Mandatory)
An adapter directory, its `manifest.json`, and any local executable referenced by `exec.command` MUST:
- Be owned by the effective current user (`geteuid()`) or `root` (`0`).
- NOT have group-write (`0020`) or world-write (`0002`) permission bits set.

Any adapter violating these checks MUST be skipped by the broker with a warning on `stderr`.

### Adapter Modes

#### 4.1 `mode: "declarative"` (Zero-Code)
Each tool in `manifest.tools` specifies an `exec.argv` array (executed directly via `execve`, **never** through `/bin/sh`). Argument placeholders of the form `{param_name}` interpolate strictly into a single `argv` element—preventing shell injection by construction.

#### 4.2 `mode: "executable"` (Any Language)
The broker spawns `exec.command` lazily on demand and communicates using newline-delimited MCP JSON-RPC 2.0 over `stdin`/`stdout`. Adapters MUST log diagnostics exclusively to `stderr`. Idle adapters are terminated gracefully (`SIGTERM`) after `exec.idle_timeout_secs` (default `120`).

---

## 5. Standard Traits

Traits are versioned capability contracts defined in `spec/traits/*.json`. Declaring a trait guarantees that an app or adapter provides the trait's required tools/resources with compatible input schemas:

- `org.abertura.trait.context.v1` — Resource `abertura://context` returning JSON active state
- `org.abertura.trait.window.v1` — Compositor window & workspace inspection/focus
- `org.abertura.trait.navigator.v1` — File/location navigation & item selection
- `org.abertura.trait.document.v1` — Text/document inspection & editing
- `org.abertura.trait.media.v1` — Playback status & transport controls
- `org.abertura.trait.terminal.v1` — Terminal tab/scrollback inspection & input
- `org.abertura.trait.ui.v1` — In-process live UI tree inspection & interaction (`ui_snapshot` with automatic popup/dialog capture, `ui_trigger`, `ui_set_text`, `ui_send_keys`, `ui_scroll`) with automatic password-field redaction

Apps and adapters MAY expose any number of additional custom tools alongside standard traits.

---

## 6. Broker Core MCP Surface

To prevent LLM context-window bloat regardless of how many apps or adapters are installed, `aberturad` exposes 5 core tools by default:

1. `desktop_list_apps` — Lists live instances, active/available adapters, traits, tier, and currently focused window (if a `window.v1` provider is available).
2. `desktop_get_context` — Reads `abertura://context` from a specified `app_id` or automatically from the currently focused app.
3. `desktop_list_tools` — Lists tools for a specific `app_id` or filters across available apps with an optional `query` string.
4. `desktop_call` — Routes a tool call (`app_id`, `tool`, `arguments`, optional `instance_id`) after passing policy checks.
5. `desktop_mount_app` — Dynamically promotes an app's tools into the broker's top-level `tools/list` (`<app_id>__<tool>`) and emits `notifications/tools/list_changed`.

---

## 7. Security & Policy Model

Configuration lives at `$XDG_CONFIG_HOME/abertura/policy.toml`:

```toml
default_read_only = "allow"
default_mutating = "allow"
default_destructive = "deny"

denylist_apps = [
  "org.keepassxc.KeePassXC",
  "keepassxc",
  "bitwarden",
  "1password",
  "pinentry",
  "polkit-gnome-authentication-agent-1"
]

[apps.folio]
read_only = "allow"
mutating = "allow"
destructive = "deny"
```

- Every tool SHOULD declare MCP `annotations.readOnlyHint` and `annotations.destructiveHint`.
- Tools without annotations default to **mutating** (`readOnlyHint = false, destructiveHint = false`).
- Denylisted apps are hidden from `desktop_list_apps`, `desktop_get_context`, `desktop_call`, and Tier-3 AT-SPI2 inspection.
