#!/usr/bin/env python3
"""Verify a built wheel using uvx: --version run + stdio initialize & clean EOF exit."""

import argparse
import json
import os
import shutil
import subprocess
from pathlib import Path


def base_uv_cmd() -> list[str]:
    uvx = shutil.which("uvx")
    if uvx:
        return [uvx]
    uv = shutil.which("uv")
    if uv:
        return [uv, "tool", "run"]
    raise SystemExit("neither uvx nor uv found on PATH")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("wheel", type=Path)
    ap.add_argument("--expect-version")
    args = ap.parse_args()

    wheel = str(args.wheel.resolve())
    base = base_uv_cmd()

    ver = subprocess.run(
        [*base, "--no-index", "--from", wheel, "xianyu-mcp", "--version"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=90,
    )
    assert ver.returncode == 0, (ver.stdout, ver.stderr)
    if args.expect_version:
        assert args.expect_version in ver.stdout, (args.expect_version, ver.stdout)

    env = dict(os.environ)
    env["XIANYU_MCP_NO_WT_TAB"] = "1"
    env["EGO_MCP_TOKEN"] = ""
    env["EGO_MCP_URL"] = "http://127.0.0.1:1/mcp"
    req = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "wheel-verify", "version": "1"},
            },
        }
    ) + "\n"
    proc = subprocess.run(
        [*base, "--no-index", "--from", wheel, "xianyu-mcp", "stdio"],
        input=req,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=60,
        env=env,
    )
    assert proc.returncode == 0, (proc.returncode, proc.stdout, proc.stderr)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    assert len(lines) == 1, (lines, proc.stderr)
    msg = json.loads(lines[0])  # must be pure valid JSON on every stdout line
    assert msg["id"] == 1 and msg["result"]["serverInfo"]["name"] == "xianyu", msg
    print(f"verify_wheel_uv OK for {args.wheel.name}")


if __name__ == "__main__":
    main()
