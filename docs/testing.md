# End-to-end testing

The test uses the official Super Productivity 20.4.0 web UI in an isolated Chrome profile, the Rust HTTP binary and a temporary in-memory DAV implementation. It needs no live account. Use only a disposable **built web distribution** containing `index.html` and its assets.

## Local run

Install Chrome, a current Node.js LTS and Playwright. Set `SP_WEB` to the static web directory. If Playwright is already installed elsewhere, set `PLAYWRIGHT_PATH` to its module directory instead of installing it here.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
npm install --no-save --no-package-lock playwright
SP_WEB=/path/to/web node e2e.cjs
```

Run from the checkout root. Ports 19163 and 19164 on loopback must be free. The browser sees only the local web server. The script generates temporary SP and bearer credentials under the ignored `private/` directory. Use `SP_BIN` to select another binary. A successful run prints `PASS bidirectional`.

The test configures encrypted split sync through the UI, calls MCP, checks stale revisions and an injected 412, syncs again and exports the official state. It verifies a project, tag, Unicode task edits, completion, steps, moves, repeat configuration, reopening, deletion and archival. Finally it creates a task through the UI and searches for it via MCP. The DAV stub models the successful conditional-write contract. It does not test Linux locking.

## Optional modes

- `NO_COMPRESSION=1` selects uncompressed encryption if exposed by the client.
- `BULK=/path/to/seed.json` takes a synthetic SP export with an example live task and an empty old archive. The script generates 10,000 archived tasks. Never use a personal export as a fixture.
- `SP_E2E_REMOTE=1` expects a disposable write-enabled bridge at 127.0.0.1:19164 and an empty test DAV at 127.0.0.1:19166 under `/dav/tasks/`. Configure the [commit service](writes.md) for the log. Provide `SP_E2E_TOKEN` and `SP_E2E_KEY` matching this lab only. Run separately from the local test. The remote server retains generated test records.
- `TRACE=1` enables more diagnostic output. Review logs before sharing.

For the concurrency experiment, send two different valid encrypted heads to an isolated gate with the same current If-Match. Hold the last bytes of the first PUT until the second one finishes. Verify one success, one 412 and a GET matching the winner. This modifies the test folder.
