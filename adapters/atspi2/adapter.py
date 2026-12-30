#!/usr/bin/env python3
"""Tier-3 universal AT-SPI2 accessibility fallback adapter (zero screenshots)."""

import os
import sys

for candidate in (
    os.environ.get("ABERTURA_SDK_PATH", ""),
    os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "sdks", "python")),
    os.path.expanduser("~/.local/share/abertura/sdk"),
):
    if candidate and os.path.isdir(candidate) and candidate not in sys.path:
        sys.path.insert(0, candidate)

from abertura_sdk import AberturaAdapter

app = AberturaAdapter(name="atspi2", version="0.1.0")
DENYLIST = {"keepassxc", "org.keepassxc.keepassxc", "bitwarden", "1password", "pinentry"}


def _load_atspi():
    try:
        import gi  # type: ignore

        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi  # type: ignore

        return Atspi
    except Exception:
        return None


def _walk_tree(Atspi, node, max_depth: int, max_nodes: int, counter: list, depth: int = 0):
    if node is None or depth > max_depth or counter[0] >= max_nodes:
        return None
    counter[0] += 1
    role = node.get_role_name() or ""
    name = node.get_name() or ""
    item = {"ref": f"n{counter[0]}", "role": role, "name": name}

    children = []
    try:
        child_count = node.get_child_count()
    except Exception:
        child_count = 0

    for i in range(min(child_count, 50)):
        if counter[0] >= max_nodes:
            break
        try:
            child = node.get_child_at_index(i)
        except Exception:
            continue
        sub = _walk_tree(Atspi, child, max_depth, max_nodes, counter, depth + 1)
        if sub is not None:
            children.append(sub)
    if children:
        item["children"] = children
    return item


def _list_desktop_apps(Atspi):
    desktop = Atspi.get_desktop(0)
    apps = []
    for i in range(desktop.get_child_count()):
        child = desktop.get_child_at_index(i)
        if child is None:
            continue
        name = (child.get_name() or "").strip()
        if not name or name.lower() in DENYLIST:
            continue
        apps.append({"name": name, "child_count": child.get_child_count()})
    return apps


@app.context
def get_context():
    Atspi = _load_atspi()
    if Atspi is None:
        return {
            "available": False,
            "note": "python-gobject + at-spi2-core not installed; install python-gobject to enable Tier-3 fallback.",
        }
    return {"available": True, "accessible_apps": _list_desktop_apps(Atspi)}


@app.tool(
    name="list_accessible_apps",
    description="List desktop apps currently publishing an AT-SPI2 accessibility tree (zero screenshots)",
    read_only=True,
    idempotent=True,
)
def list_accessible_apps(_args):
    Atspi = _load_atspi()
    if Atspi is None:
        return {
            "available": False,
            "apps": [],
            "note": "Install python-gobject and at-spi2-core to inspect AT-SPI2 trees.",
        }
    return {"available": True, "apps": _list_desktop_apps(Atspi)}


@app.tool(
    name="snapshot_app",
    description="Return a structured JSON accessibility tree snapshot for a running app (zero screenshots)",
    input_schema={
        "type": "object",
        "required": ["app_id"],
        "properties": {
            "app_id": {"type": "string", "description": "Application name or app_id"},
            "max_depth": {"type": "integer", "description": "Maximum tree depth (default 4)"},
            "max_nodes": {"type": "integer", "description": "Maximum nodes returned (default 120)"},
        },
    },
    read_only=True,
    idempotent=True,
)
def snapshot_app(args):
    target = (args.get("app_id") or "").strip().lower()
    if target in DENYLIST:
        raise PermissionError(f"app '{target}' is excluded by Abertura security denylist")
    max_depth = int(args.get("max_depth") or 4)
    max_nodes = int(args.get("max_nodes") or 120)

    Atspi = _load_atspi()
    if Atspi is None:
        return {
            "available": False,
            "app_id": target,
            "note": "Install python-gobject and at-spi2-core to enable Tier-3 AT-SPI2 snapshots.",
        }

    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        child = desktop.get_child_at_index(i)
        if child is None:
            continue
        name = (child.get_name() or "").strip()
        if target in name.lower():
            tree = _walk_tree(Atspi, child, max_depth, max_nodes, [0], 0)
            return {"available": True, "app_id": name, "tree": tree}

    return {"available": True, "app_id": target, "tree": None, "note": "App not found on AT-SPI2 bus"}


if __name__ == "__main__":
    app.run_stdio()
