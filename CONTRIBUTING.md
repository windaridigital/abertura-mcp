# Contributing to Abertura

Abertura is designed so anyone can add support for a Linux desktop app in **5–15 minutes**, in **any language**—or with **zero code**.

## Two Ways to Contribute an Adapter

### Option A: Zero-Code Declarative Adapter (~5 minutes)
Best for apps that already expose a clean CLI (e.g., `kitty @`, `wezterm cli`, `swaymsg`, `niri msg`, `playerctl`).

1. Scaffold the folder:
   ```bash
   cargo run -p abertura -- init-adapter myapp --mode declarative
   ```
2. Edit `adapters/myapp/manifest.json` to map MCP tools to safe `argv` command arrays (Abertura never invokes a shell, preventing injection).
3. Verify it:
   ```bash
   cargo run -p abertura -- verify adapters/myapp
   ```
4. Open a PR!

### Option B: Executable MCP Adapter (~15 minutes, any language)
Best for apps with D-Bus interfaces, Unix sockets, or rich state transformations (Python, Rust, Go, Bash, Node, etc.).

1. Scaffold the folder:
   ```bash
   cargo run -p abertura -- init-adapter myapp --mode python
   ```
2. Implement your tools using `sdks/python/abertura_sdk.py` (zero external dependencies) or standard newline-delimited MCP JSON-RPC 2.0 over `stdio`.
3. Declare any [Standard Traits](spec/traits/) your adapter satisfies (e.g., `org.abertura.trait.media.v1`, `org.abertura.trait.document.v1`).
4. Mark every tool accurately with `readOnlyHint` and `destructiveHint` so the broker's security policy can gate risky operations.
5. Verify it locally:
   ```bash
   cargo run -p abertura -- verify adapters/myapp
   ```
6. Open a PR!

## Adapter Rules Checked by CI

Every PR touching `adapters/` is automatically verified by `abertura verify`:
- `manifest.json` conforms to `spec/schemas/adapter-manifest.schema.json`.
- Adapter directory, manifest, and executable are not group- or world-writable (`chmod go-w`).
- Every declared `trait` has all required tools and resources implemented.
- Executable adapters answer `initialize` / `server/discover` and `tools/list` cleanly within timeout and never write non-JSON-RPC noise to `stdout` (log to `stderr` only).
- `registry/index.json` stays up to date (`abertura build-index`).
