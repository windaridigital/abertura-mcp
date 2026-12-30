#!/usr/bin/env python3
"""XDG .desktop application discovery and launcher adapter."""

import configparser
import os
import shlex
import shutil
import subprocess
import sys

for candidate in (
    os.environ.get("ABERTURA_SDK_PATH", ""),
    os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "sdks", "python")),
    os.path.expanduser("~/.local/share/abertura/sdk"),
):
    if candidate and os.path.isdir(candidate) and candidate not in sys.path:
        sys.path.insert(0, candidate)

from abertura_sdk import AberturaAdapter

app = AberturaAdapter(name="launcher", version="0.1.0")


def desktop_dirs():
    data_home = os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share"))
    data_dirs = os.environ.get("XDG_DATA_DIRS", "/usr/local/share:/usr/share").split(":")
    return [os.path.join(d, "applications") for d in [data_home, *data_dirs] if d]


def scan_apps():
    found = {}
    for d in desktop_dirs():
        if not os.path.isdir(d):
            continue
        for entry in sorted(os.listdir(d)):
            if not entry.endswith(".desktop"):
                continue
            app_id = entry[:-8]
            if app_id in found:
                continue
            path = os.path.join(d, entry)
            cp = configparser.RawConfigParser(interpolation=None)
            try:
                cp.read(path, encoding="utf-8")
                if not cp.has_section("Desktop Entry"):
                    continue
                sec = cp["Desktop Entry"]
                if sec.get("Type") != "Application":
                    continue
                if sec.get("NoDisplay", "").lower() == "true" or sec.get("Hidden", "").lower() == "true":
                    continue
                found[app_id] = {
                    "app_id": app_id,
                    "name": sec.get("Name", app_id),
                    "comment": sec.get("Comment", ""),
                    "categories": [c for c in sec.get("Categories", "").split(";") if c],
                    "wm_class": sec.get("StartupWMClass", ""),
                    "exec": sec.get("Exec", ""),
                    "desktop_file": path,
                }
            except Exception:
                continue
    return found


@app.context
def get_context():
    apps = scan_apps()
    return {"installed_app_count": len(apps)}


@app.tool(
    name="list_installed_apps",
    description="Search installed Linux desktop applications from XDG .desktop files",
    input_schema={
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Optional filter matching app_id, name, or comment"},
            "limit": {"type": "integer", "description": "Max results (default 30)"},
        },
    },
    read_only=True,
    idempotent=True,
)
def list_installed_apps(args):
    query = (args.get("query") or "").strip().lower()
    limit = int(args.get("limit") or 30)
    apps = list(scan_apps().values())
    if query:
        apps = [
            a
            for a in apps
            if query in a["app_id"].lower()
            or query in a["name"].lower()
            or query in a["comment"].lower()
        ]
    slim = [
        {"app_id": a["app_id"], "name": a["name"], "comment": a["comment"], "wm_class": a["wm_class"]}
        for a in apps[:limit]
    ]
    return {"apps": slim, "total_matched": len(apps)}


@app.tool(
    name="launch_app",
    description="Launch an installed desktop application cleanly by its XDG app_id",
    input_schema={
        "type": "object",
        "required": ["app_id"],
        "properties": {
            "app_id": {"type": "string", "description": "Desktop app_id (e.g. folio, omawrite)"},
        },
    },
    read_only=False,
)
def launch_app(args):
    app_id = (args.get("app_id") or "").strip()
    apps = scan_apps()
    if app_id not in apps:
        raise ValueError(f"app_id '{app_id}' not found in XDG application directories")
    entry = apps[app_id]

    if shutil.which("gtk-launch"):
        subprocess.Popen(
            ["gtk-launch", app_id],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return {"ok": True, "app_id": app_id, "method": "gtk-launch"}

    raw_exec = entry["exec"]
    tokens = [t for t in shlex.split(raw_exec) if not (len(t) == 2 and t.startswith("%"))]
    if not tokens:
        raise RuntimeError(f"empty Exec line for {app_id}")
    subprocess.Popen(
        tokens,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    return {"ok": True, "app_id": app_id, "method": "exec"}


if __name__ == "__main__":
    app.run_stdio()
