# Deployment

[Overview](../README.md) · [Write protocol](writes.md) · [Testing](testing.md)

Start with read-only access. The bridge never needs a running desktop app. The device where you edit tasks still needs to finish a WebDAV sync before those changes are visible.

## Locate the sync folder

In Super Productivity enable WebDAV, Data Encryption and split file sync (called Surgical sync in the tested client). Finish the first successful sync. Combine the base URL and sync folder to get the directory containing `sync-ops.json`. If the base is `https://dav.example.org/dav` and the folder is `/tasks`, use `https://dav.example.org/dav/tasks/`.

Use the final URL including its trailing slash. The bridge rejects embedded credentials, queries and fragments. Redirects and system HTTP proxies are disabled. Only loopback test endpoints may use plain HTTP.

## Build and install

Use a current stable Rust toolchain (edition 2024). On Debian or Ubuntu, install a C compiler and linker with `sudo apt-get install build-essential` if needed. Run from the repository root.

```sh
cargo build --release --locked --bin sp-bridge
sudo install -m 0755 target/release/sp-bridge /usr/local/bin/sp-bridge
```

Windows users can point an MCP client directly at `target\release\sp-bridge.exe`. The optional Linux helper, service unit and commit service are independent of the stdio protocol.

## Credentials

For an interactive Linux check without writing passwords to disk, use [scripts/check.py](../scripts/check.py) as described in the [quick start](../README.md#first-read). Set `SP_BIN` to select another binary. The helper explicitly constructs a read-only environment and takes missing passwords through the terminal. It prints a bearer token only in interactive server mode.

For a persistent service, store one UTF-8 value per file outside the repository. The bridge drops trailing CR/LF. In Bash, as the user who will launch the stdio server, run the following.

```bash
umask 077
secrets="$HOME/.config/sp-bridge"
mkdir -p "$secrets"
read -rsp 'WebDAV password: ' dav && printf '%s' "$dav" > "$secrets/dav"
printf '\n'
read -rsp 'SP Data Encryption password: ' key && printf '%s' "$key" > "$secrets/key"
printf '\n'
unset dav key
export SP_URL='https://dav.example.org/dav/tasks/'
export SP_USER='example'
export SP_DAV_FILE="$secrets/dav"
export SP_KEY_FILE="$secrets/key"
```

For stdio leave `SP_LISTEN` unset. Configure the absolute binary and credential paths in the MCP client as shown in [README](../README.md). Shell variable expansion inside JSON depends on the client. Plain absolute paths work across clients. The bridge expects newline-delimited MCP requests on stdin.

## Streamable HTTP

For foreground hosting with the same exported variables, generate a fresh token and run the following.

```bash
openssl rand -hex 32 > "$secrets/token"
export SP_TOKEN_FILE="$secrets/token"
export SP_LISTEN=127.0.0.1:8765
/usr/local/bin/sp-bridge
```

Connect to `http://127.0.0.1:8765/mcp` with the HTTP header `Authorization: Bearer <token>`. Use the token file's contents without its trailing newline. Use a native MCP client that accepts JSON responses and custom headers. The HTTP transport is stateless and rejects requests carrying an Origin header. Use the same literal address and port for the Host header as the listener.

On a separate computer forward the port to the same local port. Replace `user@host` with your SSH destination.

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:8765:127.0.0.1:8765 user@host
```

The MCP client on that computer uses the same loopback URL. For the temporary helper, an alternative is to log in with the same port forwarding flags but omit `-N`, then run the helper in that shell. Keep the terminal open.

## Persistent read-only Linux service

The [sample unit](../deploy/sp-bridge.service) uses systemd credentials and a dynamic service user. Use a modern systemd with `LoadCredential=` and the `%d` credentials directory specifier. Stop the foreground listener first. In the same Bash shell as above, with all three files created, run the following.

```bash
sudo install -d -m 0700 /etc/sp-bridge
sudo install -m 0600 "$secrets/dav" "$secrets/key" "$secrets/token" /etc/sp-bridge/
printf 'SP_URL=%s\nSP_USER=%s\n' "$SP_URL" "$SP_USER" | sudo tee /etc/sp-bridge/connection >/dev/null
sudo install -m 0644 deploy/sp-bridge.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now sp-bridge.service
systemctl status sp-bridge.service
```

The unit reads its own copies in `/etc/sp-bridge`. To rotate a credential, replace the corresponding file there and restart the unit. To stop it and disable startup, run `sudo systemctl disable --now sp-bridge.service`. A running process only proves the listener started. Use the MCP client's tool list and call `sp_status` to verify the folder and passwords.

## Environment reference

| Variable | Meaning |
| --- | --- |
| `SP_URL`, `SP_USER` | WebDAV folder URL and Basic auth username |
| `SP_DAV_FILE`, `SP_KEY_FILE` | Paths to WebDAV and SP encryption passwords |
| `SP_LISTEN` | Optional numeric loopback address and port. Omit for stdio |
| `SP_TOKEN_FILE` | Required for HTTP, bearer token with at least 32 bytes |
| `SP_WRITE`, `SP_CLIENT_ID` | Experimental opt-in described in [write requirements](writes.md) |

## Troubleshooting

| Symptom | Check |
| --- | --- |
| HTTP 401 at `/mcp` | Use the session's bearer token. Remove Origin from the native client's requests |
| WebDAV GET 401 or 403 | Check the DAV username, app password and permissions |
| WebDAV GET 404 | Verify the exact folder, trailing slash, first sync and split file mode |
| SP authentication failed | Check Data Encryption password, including whitespace |
| Unexpected file format, migration, gap or unsupported action | Finish syncing in the official client. If the error remains, record the SP version and action code. Exclude task content, exports, tokens and server addresses from bug reports |
| 412 / conflict | Read again and reconsider the change against the new revision |
| Commit unconfirmed | Query the target before retrying. A disconnected request can still commit |
| 428 on an existing head | A client attempted an unconditional replacement. See [maintenance limitations](writes.md#maintenance) |

The bridge limits encrypted files to 32 MiB and gzip expansion to less than 64 MiB. A full operations buffer requires a successful compaction by the official client.
