#!/usr/bin/env python3
"""Hyprland compositor adapter for Abertura using native Hyprland Unix IPC socket."""

import json
import os
import socket
import sys

for candidate in (
    os.environ.get("ABERTURA_SDK_PATH", ""),
    os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "sdks", "python")),
    os.path.expanduser("~/.local/share/abertura/sdk"),
):
    if candidate and os.path.isdir(candidate) and candidate not in sys.path:
        sys.path.insert(0, candidate)

from abertura_sdk import AberturaAdapter

app = AberturaAdapter(name="hyprland", version="0.1.0")


def _hypr_socket_path() -> str:
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE", "").strip()
    if not sig:
        raise RuntimeError("HYPRLAND_INSTANCE_SIGNATURE is not set")
    runtime = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    primary = os.path.join(runtime, "hypr", sig, ".socket.sock")
    if os.path.exists(primary):
        return primary
    return os.path.join("/tmp", "hypr", sig, ".socket.sock")


def hypr_ipc(cmd: str) -> str:
    sock_path = _hypr_socket_path()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(2.0)
        s.connect(sock_path)
        s.sendall(cmd.encode("utf-8"))
        chunks = []
        while True:
            data = s.recv(65536)
            if not data:
                break
            chunks.append(data)
    return b"".join(chunks).decode("utf-8", errors="replace")


def hypr_json(cmd: str):
    raw = hypr_ipc(f"j/{cmd}")
    return json.loads(raw) if raw.strip() else {}


def _normalize_window(w: dict) -> dict:
    return {
        "address": w.get("address", ""),
        "app_id": w.get("class") or w.get("initialClass") or "",
        "class": w.get("class", ""),
        "title": w.get("title", ""),
        "pid": w.get("pid"),
        "workspace": (w.get("workspace") or {}).get("name", ""),
        "workspace_id": (w.get("workspace") or {}).get("id"),
        "floating": w.get("floating", False),
        "fullscreen": bool(w.get("fullscreen", 0)),
    }


@app.context
def get_context():
    active = hypr_json("activewindow")
    ws = hypr_json("activeworkspace")
    return {
        "compositor": "hyprland",
        "focused_window": _normalize_window(active) if active else None,
        "active_workspace": {
            "id": ws.get("id"),
            "name": ws.get("name"),
            "windows": ws.get("windows"),
        },
    }


@app.tool(
    name="get_focused_window",
    description="Return metadata for the currently focused Hyprland window without screenshots",
    read_only=True,
    idempotent=True,
)
def get_focused_window(_args):
    active = hypr_json("activewindow")
    return _normalize_window(active) if active else {"app_id": "", "title": ""}


@app.tool(
    name="list_windows",
    description="List all open Hyprland windows with app_id, title, pid, and workspace",
    read_only=True,
    idempotent=True,
)
def list_windows(_args):
    clients = hypr_json("clients")
    return {"windows": [_normalize_window(w) for w in clients]}


@app.tool(
    name="list_workspaces",
    description="List active Hyprland workspaces",
    read_only=True,
    idempotent=True,
)
def list_workspaces(_args):
    workspaces = hypr_json("workspaces")
    return {
        "workspaces": [
            {
                "id": ws.get("id"),
                "name": ws.get("name"),
                "monitor": ws.get("monitor"),
                "windows": ws.get("windows"),
            }
            for ws in workspaces
        ]
    }


@app.tool(
    name="focus_window",
    description="Focus a window by Hyprland address (e.g. 0x...) or app_id/class",
    input_schema={
        "type": "object",
        "properties": {
            "address": {"type": "string", "description": "Window address from list_windows"},
            "app_id": {"type": "string", "description": "Window class/app_id to focus"},
        },
    },
    read_only=False,
)
def focus_window(args):
    address = (args.get("address") or "").strip()
    app_id = (args.get("app_id") or "").strip()
    if address:
        selector = f"address:{address}"
    elif app_id:
        selector = f"class:^{app_id}$"
    else:
        raise ValueError("provide either 'address' or 'app_id'")
    resp = hypr_ipc(f"dispatch focuswindow {selector}").strip()
    return {"ok": resp == "ok", "response": resp, "selector": selector}


if __name__ == "__main__":
    app.run_stdio()
