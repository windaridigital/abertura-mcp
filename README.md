# Abertura

**An open standard and MCP broker letting Linux desktop apps speak directly to AI agents — zero screenshots, zero video streaming.**

*Abertura* (Portuguese/Spanish for *opening / aperture / doorway*) gives Linux desktop applications a clean, structured, permissioned opening to talk directly to AI agents and computer-use tools via the **Model Context Protocol (MCP)**—**no screenshots, no video streaming, no pixel-coordinate guessing**.

## Why Abertura?

Windows has the On-Device Agent Registry, macOS has App Intents, and the web has WebMCP. Linux had no standard way for running desktop apps (like `folio`, `omawrite`, Kitty, Spotify, or LibreOffice) to expose live state and actions to local agents.

Abertura solves this with **one lightweight broker daemon** (`aberturad`) and **three-tier desktop coverage**:

| Tier | How It Works | Coverage |
| :--- | :--- | :--- |
| **Tier 1 — Native Apps** | Apps embed a tiny zero-bloat SDK (e.g., `libabertura-qt`) and expose live MCP over a private Unix socket in `$XDG_RUNTIME_DIR/abertura/instances/`. Optional one-line `enableUiInspector()` adds `org.abertura.trait.ui.v1` (`ui_snapshot`, `ui_trigger`, `ui_set_text`) for live screenshot-free interaction with any Qt Quick or Qt Widgets control. | Native C++/Qt6, GTK, Rust, Python apps (`folio`, `omawrite`, etc.) |
| **Tier 2 — Community Adapters** | Self-contained folders in `adapters/` wrap existing Linux IPCs (Hyprland IPC, MPRIS2 D-Bus, Kitty/Neovim sockets, `.desktop` files) using either a **zero-code declarative JSON manifest** or an executable in **any language**. | Mainstream Linux apps on day one, without upstream changes |
| **Tier 3 — AT-SPI2 Fallback** | Queries the OS accessibility tree over D-Bus for any remaining GTK/Qt/Electron app. | Everything else—still **zero screenshots** |

## Built to Scale & Invite Contributions

- **Zero idle RAM at scale:** `aberturad` loads tiny `manifest.json` files on startup, spawns adapters lazily on demand, and hibernates idle adapters automatically.
- **Anti-bloat MCP surface:** AI agents connect to **one** MCP endpoint (`aberturad`) exposing 5 core meta-tools (`desktop_list_apps`, `desktop_get_context`, `desktop_list_tools`, `desktop_call`, `desktop_mount_app`) instead of dumping 400 tools into the context window.
- **5-minute contributions:** Add a new app with `abertura init-adapter <app>`, validate it with `abertura verify adapters/<app>`, and open a PR. CI validates schemas, permissions, and trait conformance automatically and updates `registry/index.json`.

## The Easiest Way: Just Ask Your AI Agent

You don't need to configure JSON files or write glue code by hand—just paste one of these plain-English sentences into **Google Antigravity**, **Claude Code**, **Codex**, or **Cursor** (they automatically read [AGENTS.md](AGENTS.md)):

- **Connect your AI harness (Antigravity / Claude Code / Codex):**
  > *"Install `https://github.com/windaridigital/abertura-mcp` and connect it to my AI agent so you can see and control my Linux desktop apps without screenshots."*
- **Wire Abertura into your own AI assistant (like Russell or a voice agent):**
  > *"Connect this assistant to `https://github.com/windaridigital/abertura-mcp` so it can see and control my open Linux desktop apps without taking screenshots."*
- **Add native Abertura support to a Linux desktop app:**
  > *"Add support for `https://github.com/windaridigital/abertura-mcp` to this app so AI agents can read and control it without screenshots."*

## Manual Quick Start

```bash
git clone https://github.com/windaridigital/abertura-mcp.git
cd abertura-mcp
./install.sh
```

Then inspect your live desktop (zero screenshots):

```bash
# List live Abertura apps, focused window, and installed adapters
abertura ls

# Read live semantic context of the focused app
abertura context

# Print the 5-line MCP config for your AI agent
abertura connect
abertura connect claude-code
```

### Connecting Any AI Agent (Done Once)

You never connect an AI agent to individual desktop apps—connect your agent to `aberturad` **once**, and every Tier-1 native app and installed adapter appears automatically:

```json
{
  "mcpServers": {
    "abertura": {
      "command": "aberturad",
      "args": ["--stdio"]
    }
  }
}
```

## Repository Structure

```text
abertura-mcp/
├── spec/          # Normative v0.1 specification, JSON schemas, and Standard Traits
├── broker/        # Rust Cargo workspace: abertura-core, aberturad (MCP daemon), abertura (CLI)
├── sdks/          # Tiny drop-in SDKs: cpp-qt (libabertura-qt), python (abertura_sdk.py)
├── adapters/      # Community adapter registry (folio, hyprland, mpris2, launcher, atspi2, kitty)
├── examples/      # Reference native apps (qt-notepad)
└── registry/      # Auto-generated adapter index for `abertura install`
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) to add a new desktop app adapter in 5–15 minutes.

## License

MIT — see [LICENSE](LICENSE).
