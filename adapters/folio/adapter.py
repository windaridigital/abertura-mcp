#!/usr/bin/env python3
"""Tier-2 Folio adapter for stock Folio installations (zero screenshots).

When a Tier-1 native Abertura build of Folio is running, aberturad automatically
prefers Tier 1. When stock Folio is installed (or Folio is closed), this adapter
provides full navigator.v1 + file/folder creation tools and reflects changes in
Folio via org.freedesktop.FileManager1 / `folio`.
"""

import os
import pathlib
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

app = AberturaAdapter(name="folio", version="0.1.0")

STATE = {
    "location": os.path.expanduser("~"),
    "selected": [],
}


def _resolve_folder(folder: str | None) -> str:
    raw = (folder or "").strip()
    if not raw:
        return STATE["location"]
    expanded = os.path.expanduser(raw)
    return os.path.abspath(expanded)


def _validate_name(name: str) -> str:
    clean = (name or "").strip()
    if not clean or clean in (".", "..") or "/" in clean or "\\" in clean or "\0" in clean:
        raise ValueError(f"invalid entry name: {name!r}")
    return clean


def _show_in_folio(path: str, is_folder: bool = False) -> None:
    uri = pathlib.Path(path).resolve().as_uri()
    if shutil.which("busctl"):
        method = "ShowFolders" if is_folder else "ShowItems"
        res = subprocess.run(
            [
                "busctl",
                "--user",
                "call",
                "org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1",
                method,
                "ass",
                "1",
                uri,
                "",
            ],
            capture_output=True,
            text=True,
            timeout=2.0,
        )
        if res.returncode == 0:
            return
    if shutil.which("folio"):
        subprocess.Popen(
            ["folio", path],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )


@app.context
def get_context():
    loc = STATE["location"]
    try:
        count = len(os.listdir(loc))
    except OSError:
        count = 0
    return {
        "location": loc,
        "item_count": count,
        "selected": STATE["selected"],
    }


@app.tool(
    name="get_location",
    description="Return the current folder path tracked by the Folio adapter",
    read_only=True,
    idempotent=True,
)
def get_location(_args):
    return {"location": STATE["location"]}


@app.tool(
    name="navigate",
    description="Open a folder in Folio",
    input_schema={
        "type": "object",
        "required": ["path"],
        "properties": {
            "path": {"type": "string", "description": "Absolute or ~-prefixed folder path"},
        },
    },
    read_only=False,
)
def navigate(args):
    target = _resolve_folder(args.get("path"))
    if not os.path.isdir(target):
        raise ValueError(f"folder does not exist: {target}")
    STATE["location"] = target
    STATE["selected"] = []
    _show_in_folio(target, is_folder=True)
    return {"ok": True, "location": target}


@app.tool(
    name="list_items",
    description="List files and folders in the current (or specified) folder",
    input_schema={
        "type": "object",
        "properties": {
            "folder": {"type": "string", "description": "Optional folder path; defaults to current location"},
            "limit": {"type": "integer", "description": "Max entries to return (default 100)"},
            "show_hidden": {"type": "boolean", "description": "Include dotfiles (default false)"},
        },
    },
    read_only=True,
    idempotent=True,
)
def list_items(args):
    folder = _resolve_folder(args.get("folder"))
    limit = int(args.get("limit") or 100)
    show_hidden = bool(args.get("show_hidden", False))
    entries = []
    with os.scandir(folder) as it:
        for entry in sorted(it, key=lambda e: (not e.is_dir(follow_symlinks=False), e.name.lower())):
            if not show_hidden and entry.name.startswith("."):
                continue
            try:
                st = entry.stat(follow_symlinks=False)
                size = st.st_size
            except OSError:
                size = 0
            entries.append(
                {
                    "name": entry.name,
                    "path": entry.path,
                    "is_dir": entry.is_dir(follow_symlinks=False),
                    "size": size,
                }
            )
    return {"location": folder, "total": len(entries), "items": entries[:limit]}


@app.tool(
    name="get_selection",
    description="Return the currently selected item paths",
    read_only=True,
    idempotent=True,
)
def get_selection(_args):
    return {"location": STATE["location"], "selected": STATE["selected"]}


@app.tool(
    name="open_item",
    description="Open a file or folder with the default desktop handler (or Folio)",
    input_schema={
        "type": "object",
        "required": ["path"],
        "properties": {"path": {"type": "string"}},
    },
    read_only=False,
)
def open_item(args):
    target = os.path.abspath(os.path.expanduser((args.get("path") or "").strip()))
    if not os.path.exists(target):
        raise ValueError(f"path does not exist: {target}")
    if os.path.isdir(target):
        STATE["location"] = target
        _show_in_folio(target, is_folder=True)
    elif shutil.which("xdg-open"):
        subprocess.Popen(
            ["xdg-open", target],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    return {"ok": True, "path": target}


@app.tool(
    name="create_folder",
    description="Create a new folder without overwriting existing folders and reveal it in Folio",
    input_schema={
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": {"type": "string", "description": "New folder name (no path separators)"},
            "folder": {"type": "string", "description": "Optional parent folder; defaults to current location"},
        },
    },
    read_only=False,
)
def create_folder(args):
    name = _validate_name(args.get("name", ""))
    parent = _resolve_folder(args.get("folder"))
    if not os.path.isdir(parent):
        raise ValueError(f"target folder does not exist: {parent}")
    full = os.path.join(parent, name)
    if os.path.exists(full):
        raise FileExistsError(f"folder already exists (refusing to overwrite): {full}")
    os.mkdir(full)
    STATE["location"] = parent
    STATE["selected"] = [full]
    _show_in_folio(full, is_folder=False)
    return {"ok": True, "name": name, "path": full}


@app.tool(
    name="create_file",
    description="Create a new file without overwriting existing files and reveal it in Folio",
    input_schema={
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": {"type": "string", "description": "New file name (no path separators)"},
            "folder": {"type": "string", "description": "Optional parent folder; defaults to current location"},
            "content": {"type": "string", "description": "Optional initial UTF-8 text content (default empty)"},
        },
    },
    read_only=False,
)
def create_file(args):
    name = _validate_name(args.get("name", ""))
    parent = _resolve_folder(args.get("folder"))
    if not os.path.isdir(parent):
        raise ValueError(f"target folder does not exist: {parent}")
    full = os.path.join(parent, name)
    data = (args.get("content") or "").encode("utf-8")
    try:
        fd = os.open(full, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        raise FileExistsError(f"file already exists (refusing to overwrite): {full}")
    with os.fdopen(fd, "wb") as f:
        if data:
            f.write(data)
    STATE["location"] = parent
    STATE["selected"] = [full]
    _show_in_folio(full, is_folder=False)
    return {"ok": True, "name": name, "path": full, "bytes_written": len(data)}


@app.tool(
    name="rename_item",
    description="Rename a file or folder without overwriting an existing entry",
    input_schema={
        "type": "object",
        "required": ["path", "new_name"],
        "properties": {
            "path": {"type": "string"},
            "new_name": {"type": "string"},
        },
    },
    read_only=False,
)
def rename_item(args):
    src = os.path.abspath(os.path.expanduser((args.get("path") or "").strip()))
    new_name = _validate_name(args.get("new_name", ""))
    if not os.path.exists(src):
        raise ValueError(f"source path does not exist: {src}")
    dst = os.path.join(os.path.dirname(src), new_name)
    if os.path.exists(dst):
        raise FileExistsError(f"target already exists (refusing to overwrite): {dst}")
    os.rename(src, dst)
    STATE["selected"] = [dst]
    return {"ok": True, "path": dst}


@app.tool(
    name="trash_items",
    description="Move one or more files or folders to the system Trash (destructive)",
    input_schema={
        "type": "object",
        "required": ["paths"],
        "properties": {
            "paths": {"type": "array", "items": {"type": "string"}},
        },
    },
    read_only=False,
    destructive=True,
)
def trash_items(args):
    paths = [os.path.abspath(os.path.expanduser(p)) for p in (args.get("paths") or []) if isinstance(p, str)]
    if not paths:
        raise ValueError("paths must not be empty")
    if not shutil.which("gio"):
        raise RuntimeError("gio command not found; cannot move files to Trash safely")
    res = subprocess.run(["gio", "trash", *paths], capture_output=True, text=True, timeout=5.0)
    if res.returncode != 0:
        raise RuntimeError(res.stderr.strip() or "gio trash failed")
    return {"ok": True, "count": len(paths)}


if __name__ == "__main__":
    app.run_stdio()
