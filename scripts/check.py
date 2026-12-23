#!/usr/bin/env python3
"""Check an encrypted WebDAV folder over stdio. Prints counts, never task text."""
import argparse
import getpass
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys


def rpc(app, method, params, seq=None):
    message = dict(jsonrpc="2.0", method=method, params=params)
    if seq is not None:
        message["id"] = seq
    print(json.dumps(message), file=app.stdin, flush=True)
    if seq is None:
        return
    for line in app.stdout:
        response = json.loads(line)
        if response.get("id") == seq:
            if "error" in response:
                sys.exit(f"MCP request failed: {method}")
            return response["result"]
    sys.exit("Bridge stopped. Check the connection and configuration.")


def inspect(binary, env, fds):
    with subprocess.Popen(
        [binary], env=env, pass_fds=fds, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, text=True,
    ) as app:
        try:
            rpc(app, "initialize", dict(
                protocolVersion="2025-11-25", capabilities={},
                clientInfo=dict(name="sp-read-check", version="1"),
            ), 1)
            rpc(app, "notifications/initialized", {})
            names = {t["name"] for t in rpc(app, "tools/list", {}, 2)["tools"]}
            if names != {
                "sp_status", "sp_today", "sp_list_tasks", "sp_history",
                "sp_get_task", "sp_list_projects", "sp_list_tags", "sp_list_recurring",
            }:
                sys.exit("Unexpected read-only tool set")
            result = rpc(app, "tools/call", dict(name="sp_status", arguments={}), 3)
            data = result["structuredContent"]
            if result.get("isError"):
                sys.exit(data["error"])
            print(json.dumps({"syncVersion": data["syncVersion"], **data["result"]}))
        finally:
            app.stdin.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serve", action="store_true", help="run HTTP on loopback after the check")
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error("Use a port between 1 and 65535")
    if not hasattr(os, "memfd_create") or not Path("/proc/self/fd").exists():
        sys.exit("The interactive helper requires Linux with memfd support")
    binary = os.environ.get("SP_BIN", Path(__file__).resolve().parents[1] / "target/release/sp-bridge")
    env = {k: os.environ[k] for k in ("SP_URL", "SP_USER", "SP_DAV_FILE", "SP_KEY_FILE") if k in os.environ}
    if not env.get("SP_URL") or not env.get("SP_USER"):
        sys.exit("Set SP_URL and SP_USER before running the check")
    fds = []

    def secret(name, value):
        fd = os.memfd_create("sp-input")
        fds.append(fd)
        os.write(fd, value)
        os.lseek(fd, 0, os.SEEK_SET)
        env[name] = f"/proc/self/fd/{fd}"

    try:
        for name, prompt in [("SP_DAV_FILE", "WebDAV password"), ("SP_KEY_FILE", "SP Data Encryption password")]:
            if name not in env:
                if not sys.stdin.isatty():
                    sys.exit(f"Set {name} or run interactively")
                secret(name, getpass.getpass(prompt + ": ").encode())
        inspect(binary, env, fds)
        if args.serve:
            if not sys.stdout.isatty():
                sys.exit("Use a terminal to display the session token")
            token = secrets.token_urlsafe(32)
            secret("SP_TOKEN_FILE", token.encode())
            env["SP_LISTEN"] = f"127.0.0.1:{args.port}"
            with subprocess.Popen([binary], env=env, pass_fds=fds) as service:
                try:
                    service.wait(timeout=0.5)
                    sys.exit("Unable to start MCP")
                except subprocess.TimeoutExpired:
                    pass
                try:
                    print(f"Read-only MCP   http://{env['SP_LISTEN']}/mcp")
                    print(f"Authorization: Bearer {token}")
                    print("Press Ctrl+C to stop.")
                    sys.exit(service.wait())
                except KeyboardInterrupt:
                    pass
                finally:
                    if service.poll() is None:
                        service.terminate()
    finally:
        for fd in fds:
            os.close(fd)


if __name__ == "__main__":
    main()
