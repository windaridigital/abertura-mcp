#!/usr/bin/env python3
"""Universal MPRIS2 D-Bus adapter for Linux media players (zero external Python deps)."""

import json
import os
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

app = AberturaAdapter(name="mpris2", version="0.1.0")
PREFIX = "org.mpris.MediaPlayer2."


def _run(argv):
    res = subprocess.run(argv, capture_output=True, text=True, timeout=2.0)
    if res.returncode != 0:
        raise RuntimeError(res.stderr.strip() or f"command failed: {argv[0]}")
    return res.stdout


def list_mpris_buses():
    out = _run(["busctl", "--user", "--json=short", "list"])
    entries = json.loads(out)
    return sorted(
        e["name"] for e in entries if isinstance(e.get("name"), str) and e["name"].startswith(PREFIX)
    )


def get_prop(bus: str, iface: str, prop: str):
    out = _run(
        [
            "busctl",
            "--user",
            "--json=short",
            "get-property",
            bus,
            "/org/mpris/MediaPlayer2",
            iface,
            prop,
        ]
    )
    return json.loads(out).get("data")


def call_player(bus: str, method: str):
    _run(
        [
            "busctl",
            "--user",
            "call",
            bus,
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
            method,
        ]
    )


def inspect_player(bus: str) -> dict:
    short = bus[len(PREFIX) :]
    status = "Unknown"
    meta = {}
    try:
        status = get_prop(bus, "org.mpris.MediaPlayer2.Player", "PlaybackStatus") or "Unknown"
    except Exception:
        pass
    try:
        raw_meta = get_prop(bus, "org.mpris.MediaPlayer2.Player", "Metadata") or {}
        if isinstance(raw_meta, dict):
            for k, v in raw_meta.items():
                meta[k] = v.get("data") if isinstance(v, dict) and "data" in v else v
    except Exception:
        pass
    return {
        "player": short,
        "bus": bus,
        "status": status,
        "title": meta.get("xesam:title", ""),
        "artist": meta.get("xesam:artist", []),
        "album": meta.get("xesam:album", ""),
    }


def resolve_bus(player_arg: str = "") -> str:
    buses = list_mpris_buses()
    if not buses:
        raise RuntimeError("no active MPRIS2 media players found")
    if player_arg:
        for b in buses:
            if b == player_arg or b[len(PREFIX) :].lower().startswith(player_arg.lower()):
                return b
        raise RuntimeError(f"player '{player_arg}' not found; active: {[b[len(PREFIX):] for b in buses]}")
    # Prefer a currently Playing player
    for b in buses:
        if inspect_player(b).get("status") == "Playing":
            return b
    return buses[0]


@app.context
def get_context():
    try:
        players = [inspect_player(b) for b in list_mpris_buses()]
    except Exception as exc:
        return {"players": [], "error": str(exc)}
    return {"players": players}


@app.tool(
    name="get_now_playing",
    description="Inspect currently active MPRIS2 media players, playback status, and track metadata",
    read_only=True,
    idempotent=True,
)
def get_now_playing(_args):
    players = [inspect_player(b) for b in list_mpris_buses()]
    return {"players": players}


@app.tool(
    name="play",
    description="Resume playback on an MPRIS2 media player",
    input_schema={"type": "object", "properties": {"player": {"type": "string"}}},
    read_only=False,
)
def play(args):
    bus = resolve_bus(args.get("player", ""))
    call_player(bus, "Play")
    return {"ok": True, "player": bus[len(PREFIX) :], "action": "play"}


@app.tool(
    name="pause",
    description="Pause playback on an MPRIS2 media player",
    input_schema={"type": "object", "properties": {"player": {"type": "string"}}},
    read_only=False,
)
def pause(args):
    bus = resolve_bus(args.get("player", ""))
    call_player(bus, "Pause")
    return {"ok": True, "player": bus[len(PREFIX) :], "action": "pause"}


@app.tool(
    name="toggle",
    description="Toggle play/pause on an MPRIS2 media player",
    input_schema={"type": "object", "properties": {"player": {"type": "string"}}},
    read_only=False,
)
def toggle(args):
    bus = resolve_bus(args.get("player", ""))
    call_player(bus, "PlayPause")
    return {"ok": True, "player": bus[len(PREFIX) :], "action": "toggle"}


@app.tool(
    name="next",
    description="Skip to the next track on an MPRIS2 media player",
    input_schema={"type": "object", "properties": {"player": {"type": "string"}}},
    read_only=False,
)
def next_track(args):
    bus = resolve_bus(args.get("player", ""))
    call_player(bus, "Next")
    return {"ok": True, "player": bus[len(PREFIX) :], "action": "next"}


@app.tool(
    name="previous",
    description="Go to the previous track on an MPRIS2 media player",
    input_schema={"type": "object", "properties": {"player": {"type": "string"}}},
    read_only=False,
)
def previous_track(args):
    bus = resolve_bus(args.get("player", ""))
    call_player(bus, "Previous")
    return {"ok": True, "player": bus[len(PREFIX) :], "action": "previous"}


if __name__ == "__main__":
    app.run_stdio()
