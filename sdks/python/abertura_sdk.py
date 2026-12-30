"""Zero-dependency Python SDK for writing Abertura Tier-2/3 MCP adapters."""

from __future__ import annotations

import json
import sys
from typing import Any, Callable, Dict, List, Optional

PROTOCOL_VERSION = "2025-03-26"


class AberturaAdapter:
    def __init__(self, name: str, version: str = "0.1.0") -> None:
        self.name = name
        self.version = version
        self._tools: Dict[str, Dict[str, Any]] = {}
        self._context_fn: Optional[Callable[[], Any]] = None

    def context(self, fn: Callable[[], Any]) -> Callable[[], Any]:
        self._context_fn = fn
        return fn

    def tool(
        self,
        name: str,
        description: str,
        input_schema: Optional[Dict[str, Any]] = None,
        *,
        read_only: bool = False,
        destructive: bool = False,
        idempotent: bool = False,
        open_world: bool = False,
    ) -> Callable[[Callable[[Dict[str, Any]], Any]], Callable[[Dict[str, Any]], Any]]:
        schema = input_schema or {"type": "object", "properties": {}}

        def decorator(fn: Callable[[Dict[str, Any]], Any]) -> Callable[[Dict[str, Any]], Any]:
            self._tools[name] = {
                "meta": {
                    "name": name,
                    "description": description,
                    "inputSchema": schema,
                    "annotations": {
                        "readOnlyHint": read_only,
                        "destructiveHint": destructive,
                        "idempotentHint": idempotent,
                        "openWorldHint": open_world,
                    },
                },
                "fn": fn,
            }
            return fn

        return decorator

    def _handle(self, req: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        if "id" not in req:
            return None
        req_id = req["id"]
        method = req.get("method", "")
        params = req.get("params") or {}

        def ok(result: Any) -> Dict[str, Any]:
            return {"jsonrpc": "2.0", "id": req_id, "result": result}

        def err(code: int, message: str) -> Dict[str, Any]:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": code, "message": message},
            }

        if method == "initialize":
            return ok(
                {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {"tools": {}, "resources": {}},
                    "serverInfo": {"name": self.name, "version": self.version},
                }
            )
        if method == "server/discover":
            return ok(
                {
                    "resultType": "complete",
                    "supportedVersions": [PROTOCOL_VERSION, "2026-07-28"],
                    "capabilities": {"tools": {}, "resources": {}},
                }
            )
        if method == "ping":
            return ok({})
        if method == "tools/list":
            return ok({"tools": [entry["meta"] for entry in self._tools.values()]})
        if method == "resources/list":
            resources: List[Dict[str, Any]] = []
            if self._context_fn is not None:
                resources.append(
                    {
                        "uri": "abertura://context",
                        "name": f"{self.name} Context",
                        "mimeType": "application/json",
                    }
                )
            return ok({"resources": resources})
        if method == "resources/read":
            uri = params.get("uri", "")
            if uri == "abertura://context" and self._context_fn is not None:
                try:
                    data = self._context_fn()
                    text = data if isinstance(data, str) else json.dumps(data)
                    return ok(
                        {
                            "contents": [
                                {
                                    "uri": uri,
                                    "mimeType": "application/json",
                                    "text": text,
                                }
                            ]
                        }
                    )
                except Exception as exc:
                    return err(-32000, str(exc))
            return err(-32602, f"unknown resource: {uri}")
        if method == "tools/call":
            tool_name = params.get("name", "")
            args = params.get("arguments") or {}
            entry = self._tools.get(tool_name)
            if entry is None:
                return err(-32602, f"unknown tool: {tool_name}")
            try:
                result = entry["fn"](args)
                text = result if isinstance(result, str) else json.dumps(result)
                return ok(
                    {
                        "content": [{"type": "text", "text": text}],
                        "structuredContent": result,
                        "isError": False,
                    }
                )
            except Exception as exc:
                return ok(
                    {
                        "content": [{"type": "text", "text": json.dumps({"error": str(exc)})}],
                        "structuredContent": {"error": str(exc)},
                        "isError": True,
                    }
                )
        return err(-32601, f"method not found: {method}")

    def run_stdio(self) -> None:
        for raw_line in sys.stdin:
            line = raw_line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError as exc:
                resp = {
                    "jsonrpc": "2.0",
                    "id": None,
                    "error": {"code": -32700, "message": f"parse error: {exc}"},
                }
                sys.stdout.write(json.dumps(resp) + "\n")
                sys.stdout.flush()
                continue

            resp = self._handle(req)
            if resp is not None:
                sys.stdout.write(json.dumps(resp) + "\n")
                sys.stdout.flush()
