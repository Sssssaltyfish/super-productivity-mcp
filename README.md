# Super Productivity MCP

[![CI](https://github.com/Sssssaltyfish/super-productivity-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Sssssaltyfish/super-productivity-mcp/actions/workflows/ci.yml) · [Download a release](https://github.com/Sssssaltyfish/super-productivity-mcp/releases/latest) · [MITNC-1.0](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/LICENSE)

[中文说明](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/README.zh-CN.md) · [Deployment](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/deployment.md) · [Write protocol and concurrency](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/writes.md) · [End-to-end tests](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/testing.md)

A lightweight Rust MCP server for an **encrypted Super Productivity WebDAV folder**. Search tasks and notes, inspect subtasks, and query completion history without keeping the desktop app running. The bridge reads the last successfully synced state. Offline edits appear after the next sync.

**Read-only by default.** Eight tools work with an existing WebDAV server. Twelve additional tools are experimental and require a separate commit service on the storage host. This is an independent project.

## Compatibility

| Area | Supported |
| --- | --- |
| Super Productivity | Tested with the 20.4.0 web client, split sync V3, schema 4 |
| Storage | WebDAV with Basic authentication and a folder containing `sync-ops.json` and its referenced snapshot |
| Data encryption | `pf_CE3__` with compression and `pf_E3__` without compression |
| MCP | stdio or stateless Streamable HTTP on loopback, JSON responses |
| Runtime | One native binary for reads. Linux local filesystem required for the optional commit service |

The bridge needs the WebDAV password **and** the separate SP Data Encryption password. It decrypts the data in memory on the host where it runs. Use a trusted client and host. A successful connection gives that MCP client access to task text, including archived notes.

Single-file V2, SuperSync, unencrypted folders, migrations and arbitrary future action codes are outside the supported format. An unknown action can block the current view. See [troubleshooting](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/deployment.md#troubleshooting).

## Install from crates.io

With a current stable Rust toolchain and a native linker, install the MCP server from [crates.io](https://crates.io/crates/sp-bridge).

```sh
cargo install sp-bridge --locked --bin sp-bridge
```

Use the installed `sp-bridge` executable in your MCP client's [stdio configuration](#first-read). Run `command -v sp-bridge` in a POSIX shell or `(Get-Command sp-bridge).Source` in PowerShell to locate it. Cargo installs binaries only. The optional [Linux helper](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/scripts/check.py) and [systemd unit](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/deploy/sp-bridge.service) are available in the repository and Linux release archives.

For experimental writes, install the additional `sp-commit` binary on the Linux storage host with `cargo install sp-bridge --locked --bin sp-commit`. Review the [routing requirements](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/writes.md) first.

## First read

Download the [release archive](https://github.com/Sssssaltyfish/super-productivity-mcp/releases/latest) for Linux x86-64, Linux ARM64 or Windows x86-64. Compare its SHA-256 digest with `SHA256SUMS` and extract it. Set `SP_BIN` to the absolute path of the extracted bridge when using the Python helper. Linux packages also include the experimental commit service. Alternatively, build from source.

Build from the checkout with a current stable Rust toolchain and a native C compiler/linker.

```sh
cargo build --locked --release --bin sp-bridge
```

On Linux with Python 3.9+ and memfd support, point the optional helper at the exact folder containing the sync log. Replace the example URL and username.

```sh
export SP_URL='https://dav.example.org/tasks/'
export SP_USER='example'
python3 scripts/check.py
```

The helper prompts for any missing passwords, checks the eight read-only tools and calls `sp_status`. It prints counts only. Use `python3 scripts/check.py --serve` to also start a temporary HTTP session at `http://127.0.0.1:8765/mcp`. Copy the session bearer token from that terminal into your MCP client. Ctrl+C ends the session.

For a direct stdio connection, create the two [credential files](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/deployment.md#credentials) and adapt this client configuration. The server itself needs no Python runtime.

```json
{
  "mcpServers": {
    "super-productivity": {
      "command": "/usr/local/bin/sp-bridge",
      "env": {
        "SP_URL": "https://dav.example.org/tasks/",
        "SP_USER": "example",
        "SP_DAV_FILE": "/path/to/dav",
        "SP_KEY_FILE": "/path/to/key"
      }
    }
  }
}
```

See [deployment](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/deployment.md) for persistent systemd hosting, SSH forwarding, HTTP authentication and configuration.

## Tools

| Read tool | What it returns |
| --- | --- |
| `sp_status` | Sync version, revision and counts of live entries, archived entries, projects and repeat rules |
| `sp_list_tasks` | Search titles and notes. Set `include_archived` to include both archives |
| `sp_today` | Open tasks scheduled or due through today, including overdue items |
| `sp_history` | Completed tasks across live and archived storage, newest completion first |
| `sp_get_task` | Full task and step details by `id` |
| `sp_list_projects` · `sp_list_tags` | IDs, names and archive flags where present |
| `sp_list_recurring` | Repeat configurations |

Try `sp_list_tasks` with `{"query":"invoice","include_archived":true,"limit":10}`, then call `sp_get_task` with an ID from the results. Lists accept `offset` and `limit` (default 30, maximum 100), `project_id`, `tag_id`, `done`, and inclusive `from` / `to` dates in YYYY-MM-DD. History filters completion dates. Other lists filter scheduled dates. Calendar calculations currently use UTC+8, with no custom day boundary.

`active` counts all entries in live storage, including steps and completed tasks awaiting archival. `archive` counts archived entries regardless of completion. `syncVersion` is a batch sequence number. It can be small after an import. Compare `revision` across pages to detect changes.

### Experimental writes

| Operation | Tools |
| --- | --- |
| Tasks and steps | `sp_create_task`, `sp_update_task`, `sp_add_subtask`, `sp_move_task` |
| Completion | `sp_complete_task`, `sp_reopen_task` |
| Organization | `sp_create_project`, `sp_create_tag` |
| Recurrence | `sp_create_recurring`, `sp_pause_recurring` |
| Removal | `sp_archive_task`, `sp_delete_task` |

Every mutation takes a recent `revision`. Read the [write requirements and failure modes](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/docs/writes.md) before testing against a disposable folder. The bridge does not run the SP scheduler, compact logs or implement all application reducers.

## License

[MIT + NO CLAUDE License (MITNC-1.0)](https://github.com/Sssssaltyfish/super-productivity-mcp/blob/main/LICENSE), using [The Shop's template](https://github.com/the-shop/mitnc/blob/c60939f0d38bcd3368c16680de33d2cf96adb87a/LICENSE). The license includes an exclusion and redistribution conditions in Section 2.

## Implementation

The MCP handler submits typed commands to one Tokio task. It validates the encrypted log, loads the referenced snapshot and replays supported operations. Archived tasks stay in compact JSON until queried. The process holds no persistent task database.

The [reference Python project](https://github.com/samuelb/superproductivity-sync-mcp) informed the feature selection. The Rust implementation targets the upstream [V3 file structures](https://github.com/super-productivity/super-productivity/blob/v20.4.0/packages/sync-providers/src/file-based-sync-data.ts), [sync adapter](https://github.com/super-productivity/super-productivity/blob/v20.4.0/src/app/op-log/sync-providers/file-based/file-based-sync-adapter.service.ts) and [action codes](https://github.com/super-productivity/super-productivity/blob/v20.4.0/src/app/op-log/persistence/compact/action-type-codes.ts).
