# Experimental writes and concurrency review

[Read-only setup](deployment.md) · [Test procedure](testing.md)

Start on a disposable sync folder. The commit service is a single-resource WebDAV handler for Linux local storage. It only protects the operations log. It cannot coordinate unrelated DAV paths, backups or offline edits on a phone.

## Why a separate service?

During an isolated Apache DAV experiment, two PUTs began with the same strong ETag. One client sent only part of its body while the other completed. Both received 204 and the last upload replaced the first. Serializing the Rust bridge's requests cannot fix a race with a second DAV client.

With the conditional handler, the first content change invalidates the old ETag. In the same interleaving the faster PUT returned 204, the late PUT returned 412, and readback matched the faster writer.

## Storage host setup

Build `cargo build --release --locked --bin sp-commit` on Linux. Run the process as an account that can read and replace the log and sync its directory. New files are mode 0600. Keep a stable directory on a local filesystem with advisory locking and atomic same-directory rename.

| Variable | Example | Purpose |
| --- | --- | --- |
| `SP_GATE_ADDR` | `127.0.0.1:8766` | Private listener |
| `SP_GATE_DIR` | `/srv/dav/tasks` | Real folder containing the operations log |
| `SP_GATE_SECRET_FILE` | `/run/credentials/proxy` | File with a separate random proxy credential, at least 32 bytes |
| `SP_GATE_PATH` | `/dav/tasks/sync-ops.json` | Literal HTTP path after proxy rewriting, shown default |

The gate receives no WebDAV password or SP encryption key. Generate the proxy secret independently, for example with `openssl rand -hex 32` and a restrictive umask. Provide the same value to the authenticating proxy. Protect proxy configuration and logs that contain this value.

**All writers must use the same gate.** Route reads and writes of the exact operations path to it, after authenticating users. An illustrative Caddy fragment for an already authenticated, path-restricted site is below. Supply `SP_GATE_PROXY_SECRET` to the Caddy process separately.

```caddyfile
handle /dav/tasks/sync-ops.json {
    reverse_proxy 127.0.0.1:8766 {
        header_up X-SP-Proxy {env.SP_GATE_PROXY_SECRET}
    }
}
```

This fragment alone does not enforce exclusivity. Keep the ordinary DAV backend private. Restrict its routes to the other required resources, including snapshots, backup files and the migration tombstone. Prevent writes to the head through alternate path spellings, direct filesystem access, MOVE, COPY or DELETE. Preserve conditional headers, response ETags, `X-SP-Commit` and the exact response bytes. Disable caching and content transformations on the log path.

Check that an authenticated GET of the head returns a strong ETag and `X-SP-Commit: cas-v1`. Verify a normal sync using the official client, including a conditional PUT. Only then start the **bridge** with `SP_WRITE=1` and a dedicated stable `SP_CLIENT_ID` (5–32 ASCII letters, digits, hyphens or underscores). Use a different ID for each independent writer. Keep the read-only service unit separate.

## Client contract

Read the task or call `sp_status`. Supply that response's `revision` with each mutation. For example, `sp_create_task` takes `{"title":"Review draft","revision":"<revision>"}`. Use the returned revision for subsequent changes if no other client intervened. On a conflict, read the latest state and decide again.

- Task edits cover title, notes, tags and untimed dates. Use `clear_day` to clear an untimed schedule.
- Completion applies to a leaf task or a step under an open non-recurring parent. It never cascades to all children. Repeat-from-completion rules have additional restrictions.
- Create a repeat rule on an open root task with a scheduled day. The official app generates subsequent instances. Pause and resume use the rule ID.
- Deletion and archival require `confirm: true` and an independent, non-recurring root task. Archive only completed tasks.

## Ordering and recovery

1. One Tokio task owns the store. A bounded queue holds 16 waiting jobs. Closed replies can be skipped before work starts. Once started, a job may finish after the client disconnects. Slow DAV calls delay later reads and writes.
2. Each call fetches the encrypted head and calculates its SHA-256 revision. A changed head must pass schema, snapshot clock, operation clock and batch checks. Replay is limited to supported changes after the snapshot. An invalid refresh returns an error. Cached generation files are assumed immutable.
3. A mutation compares the caller's revision, gate marker and strong content ETag. It stages one operation on a cloned log, advances the batch and its own vector-clock component, assigns a UUIDv7 and replays the candidate. It refuses to grow a 2,000-operation buffer further.
4. A pointer to a mutable compatibility snapshot must be pinned first. The bridge rechecks the ciphertext hash, uploads an identical copy under a fresh generation name with `If-None-Match: *`, checks it by reading it back and updates the candidate pointer. An interrupted or rejected write can leave an unreferenced encrypted copy.
5. The only publication step is a conditional PUT of `sync-ops.json`. After buffering the request, the gate locks the directory inode, reads the current head, compares the tag and syncs a temporary file. A same-directory rename makes the new version visible. It then syncs the directory. The directory lock survives replacement of the file inode. Readers see one full file with the tag calculated from those bytes. An existing head rejects blind writes with 428.
6. The bridge disables HTTP retries and redirects. A 412 indicates a conflict. After success, transport trouble or server failure, it reads the current log to check for the operation ID. If it cannot confirm the operation it returns the operation and target IDs. Inspect the target before retrying a create. The protocol has no cross-session idempotency key. A readback proves visibility, not durability after a failed directory sync.
7. A confirmed operation can be superseded by later edits. The bridge does not merge offline changes or replace the official client's conflict handling. Restoring old storage outside the gateway, changing the directory, or removing a referenced snapshot invalidates the assumptions.

## Maintenance

Force upload, repair, key changes and migrations can replace the fixed snapshot and backups before attempting an unconditional log PUT. The gate rejects that PUT for an existing head. Plan an exclusive maintenance window **before** triggering such operations. Stop bridge writes, isolate other clients, use the official client through a maintenance path, verify a coherent sync, then restore exclusive routing and check reads. The gate cannot roll back writes to other files. The bridge does not update the client's backup files or perform its own compaction.

The web-client round trip covers normal incremental sync. Mobile HTTP stacks, every reducer and recovery scenarios have not been validated.
