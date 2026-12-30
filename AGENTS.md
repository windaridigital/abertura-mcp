# AGENTS.md — Integration Playbook for AI Coding Agents

If a user asked you to **install Abertura**, **connect an AI agent to Abertura**, **add Abertura support to a desktop app**, or **write an adapter for a Linux app**, follow the matching workflow below.

Repository: `https://github.com/windaridigital/abertura-mcp`  
Full protocol spec: `spec/SPEC.md`

---

## Workflow A: Install Abertura & Connect to an MCP Harness

Use this when the user says: *"Install abertura-mcp and connect it to my agent."*

1. Clone and run the installer (builds `abertura` + `aberturad` into `~/.local/bin`, installs starter adapters into `~/.local/share/abertura/adapters/`, and creates a safe default `~/.config/abertura/policy.toml`):
   ```bash
   git clone https://github.com/windaridigital/abertura-mcp.git
   cd abertura-mcp
   ./install.sh
   ```
2. Verify installation:
   ```bash
   ~/.local/bin/abertura ls
   ```
3. Register **one** local `stdio` MCP server in the user's harness (keep all existing entries intact):
   - **Google Antigravity** (`~/.gemini/config/mcp_config.json`):
     ```json
     "abertura": {
       "command": "/home/<user>/.local/bin/aberturad",
       "args": ["--stdio"]
     }
     ```
   - **Claude Code:**
     ```bash
     claude mcp add abertura -- "$HOME/.local/bin/aberturad" --stdio
     ```
   - **OpenAI Codex CLI** (`~/.codex/config.toml`):
     ```toml
     [mcp_servers.abertura]
     command = "/home/<user>/.local/bin/aberturad"
     args = ["--stdio"]
     ```
   - **Other MCP clients (Cursor, Zed, Claude Desktop):** run `abertura connect <client>` for the exact snippet.

---

## Workflow B: Connect a Custom AI Agent / Assistant to Abertura

Use this when the user says: *"Connect `<my-agent>` to abertura-mcp so it can see and control my desktop apps without screenshots."*

1. **Discover `aberturad`:** Resolve `aberturad` from `$PATH` first, falling back to `$HOME/.local/bin/aberturad`. (If missing, offer to install it via Workflow A.)
2. **Create a lightweight MCP stdio bridge** in the agent's native language (spawn `aberturad --stdio` lazily on first use, speak newline-delimited JSON-RPC 2.0 over stdin/stdout):
   - Handshake once:
     ```json
     {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"<agent>","version":"0.1.0"}}}
     {"jsonrpc":"2.0","method":"notifications/initialized","params":{}}
     ```
   - Forward tool calls with `method: "tools/call"`.
   - Respawn cleanly if the child exits.
3. **Expose Abertura's 4 anti-bloat core tools** in the agent's tool registry (do NOT dump hundreds of per-app tools into the prompt):
   - `desktop_list_apps` (`{}`) — live Tier-1 apps, adapters, traits, and focused window.
   - `desktop_get_context` (`{"app_id"?: string}`) — structured semantic state of the focused or named app.
   - `desktop_list_tools` (`{"app_id": string, "query"?: string}`) — tool schemas for a specific app.
   - `desktop_call` (`{"app_id": string, "tool": string, "arguments"?: object, "instance_id"?: string}`) — execute a tool on a live app.
4. **Respect safety & policy:**
   - If `aberturad` returns an error containing `"requires explicit user confirmation"` or `"policy denied"`, surface it to the user (or route through the agent's confirmation UI) instead of retrying blindly.
5. **Prefer semantic context over screenshots:**
   - Instruct the agent's system prompt / router to call `desktop_get_context` or `desktop_list_apps` **before** taking screenshots whenever the user asks about or wants to control an open desktop app.
6. **Verify:** Run the agent against a live Abertura app (e.g. `folio`, `examples/qt-notepad`, or `hyprland`/`launcher` adapters) and confirm context reads and tool calls succeed with zero screenshots.

*(Alternative for Rust agents that want zero subprocesses: depend directly on `broker/abertura-core` and embed `BrokerEngine`.)*

---

## Workflow C: Add Native Tier-1 Abertura Support to a Desktop App

Use this when the user says: *"Add abertura-mcp support to this app so AI agents can control it without screenshots."*

### For C++ / Qt6 Apps (e.g., Omarchy apps like Folio, Omawrite, Omacalc)
1. Link `sdks/cpp-qt` (`Abertura::Qt`, depends only on `Qt6::Core` and `Qt6::Network`, C++17 compatible) behind an optional CMake flag (e.g., `-DAPP_ABERTURA_SDK=/path/to/abertura-mcp/sdks/cpp-qt`) so default standalone builds stay zero-dependency.
2. Instantiate `abertura::AberturaServer(appId, displayName, parent)` after the main window/controller is ready:
   - Match `appId` to the app's `.desktop` basename / `StartupWMClass`.
   - Call `addTrait(...)` for any matching [Standard Traits](spec/traits/) (`document.v1`, `navigator.v1`, `media.v1`, `terminal.v1`).
   - Register `setContextProvider(...)` returning compact JSON of live state (current document/folder, selection, cursor, counts).
   - Register tools with accurate `ToolAnnotations` (`readOnly = true` for queries, `destructive = true` for deletes/clears/overwrites).
   - Call `server->start()`.
3. See `examples/qt-notepad/main.cpp` for a complete ~70-line reference.

### For Non-Qt Apps (Rust, Python, GTK, Electron, Go, etc.)
Implement the lightweight Tier-1 Unix Domain Socket contract directly (~150 lines, zero dependencies) per `spec/SPEC.md` §3:
- Bind `0600` Unix socket at `$XDG_RUNTIME_DIR/abertura/instances/<app_id>.<pid>.sock`
- Hold exclusive `flock(LOCK_EX | LOCK_NB)` on `<app_id>.<pid>.lock`
- Atomically write `<app_id>.<pid>.json` matching `spec/schemas/instance.schema.json`
- Serve newline-delimited MCP JSON-RPC 2.0 (`initialize`, `tools/list`, `tools/call`, `resources/list`, `resources/read` for `abertura://context`).

---

## Workflow D: Add a Tier-2 Community Adapter to `abertura-mcp`

Use this when adding support for an existing Linux app without modifying its upstream source:

1. Scaffold with:
   - Zero-code CLI wrapper: `abertura init-adapter <app> --mode declarative`
   - Full IPC/D-Bus adapter: `abertura init-adapter <app> --mode python` (uses zero-dep `sdks/python/abertura_sdk.py`)
2. Ensure every tool sets `annotations.readOnlyHint` and `annotations.destructiveHint`.
3. Validate & refresh the registry index before committing:
   ```bash
   abertura verify adapters/<app>
   abertura build-index --adapters-dir adapters --output registry/index.json
   ```
