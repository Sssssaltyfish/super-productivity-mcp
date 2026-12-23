const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");
const fs = require("node:fs"),
  http = require("node:http"),
  path = require("node:path"),
  cp = require("node:child_process"),
  assert = require("node:assert/strict");
assert(process.env.SP_WEB, "Set SP_WEB to a built Super Productivity web directory");
const web = path.resolve(process.env.SP_WEB),
  base = "http://127.0.0.1:19163";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let invalid = false,
  blocked = false,
  phoneWrites = 0,
  hold;
fs.mkdirSync("private", { recursive: true });
const dir = fs.mkdtempSync("private/e2e-");
const files = new Map();
let race = false;
assert(fs.existsSync(path.join(web, "index.html")), "SP_WEB needs index.html");
const remote = process.env.SP_E2E_REMOTE === "1";
const randomSecret = () => require("node:crypto").randomBytes(32).toString("hex");
const token = remote ? process.env.SP_E2E_TOKEN : randomSecret();
const key = remote ? process.env.SP_E2E_KEY : randomSecret();
assert(key && token, "Provide SP_E2E_KEY and SP_E2E_TOKEN for the disposable remote lab");
const archiveSize = 10000;
const server = http.createServer(async (req, res) => {
  const name = req.url.split("?")[0],
    send = (code, data = "") => {
      res.writeHead(code);
      res.end(data);
    };
  if (!name.startsWith("/dav")) {
    const file = path.resolve(web, "." + name);
    if (file !== web && !file.startsWith(web + path.sep)) return send(403);
    if (name.includes("sync-config-default-override")) return send(200, "{}");
    res.setHeader(
      "Content-Type",
      {
        ".css": "text/css",
        ".js": "text/javascript",
        ".json": "application/json",
        ".wasm": "application/wasm",
      }[path.extname(file)] || "text/html",
    );
    return send(
      200,
      fs.readFileSync(
        fs.existsSync(file) && fs.statSync(file).isFile()
          ? file
          : path.join(web, "index.html"),
      ),
    );
  }
  let body = "";
  for await (const ch of req) body += ch;
  if (remote) {
    const headers = {};
    for (const h of ["content-type", "if-match", "if-none-match", "depth"])
      if (req.headers[h]) headers[h] = req.headers[h];
    const r = await fetch("http://127.0.0.1:19166" + name, {
      method: req.method,
      headers,
      body: body || undefined,
    });
    if (r.headers.get("etag")) res.setHeader("ETag", r.headers.get("etag"));
    if (r.headers.get("content-type"))
      res.setHeader("Content-Type", r.headers.get("content-type"));
    if (req.method === "PUT" && r.ok) files.set(name, { body });
    if (req.method === "PUT" && name.endsWith("sync-ops.json")) {
      if (r.ok) phoneWrites++;
      else if (r.status !== 412) blocked = true;
    }
    console.log(
      req.method,
      name,
      r.status,
      req.headers["if-match"] ? "conditional" : "",
    );
    return send(r.status, await r.text());
  }
  const f = files.get(name);
  if (process.env.TRACE)
    console.log(req.method, name, body.length, req.headers["if-match"]);
  if (req.method === "MKCOL") return send(201);
  if (req.method === "PUT") {
    if (race && name.endsWith("sync-ops.json")) {
      race = false;
      return send(412);
    }
    if (req.headers["if-match"] && req.headers["if-match"] !== f?.tag)
      return send(412);
    const tag =
      '"' +
      require("node:crypto").createHash("sha256").update(body).digest("hex") +
      '"';
    files.set(name, { tag, body });
    res.setHeader("ETag", tag);
    return send(201);
  }
  if (!f) return send(404);
  res.setHeader("ETag", f.tag);
  res.setHeader("X-SP-Commit", "cas-v1");
  return send(200, f.body);
});
(async () => {
  await new Promise((ok) => server.listen(19163, "127.0.0.1", ok));
  const b = await chromium.launch({ channel: "chrome" });
  let page, bridge;
  try {
    page = await b.newPage({
      serviceWorkers: "block",
      locale: "en-US",
      timezoneId: "Asia/Shanghai",
    });
    page.setDefaultTimeout(4200);
    if (process.env.TRACE)
      page.on("console", async (msg) => {
        if (
          ["error", "warning"].includes(msg.type()) &&
          /valid|error|repair|invalid/i.test(msg.text())
        ) {
          for (const a of msg.args())
            console.log(
              "SP",
              JSON.stringify(await a.jsonValue().catch(() => ""))?.slice(
                0,
                350,
              ),
            );
        }
      });
    page.on("console", (msg) => {
      if (
        /Typia validation failed|repair executed|State validation failed/i.test(
          msg.text(),
        )
      )
        invalid = true;
    });
    await page.route("**/*", async (r) => {
      const url = r.request().url();
      if (!url.startsWith(base + "/")) return r.abort();
      if (hold && url.startsWith(base + "/dav/")) await hold;
      return r.continue();
    });
    await page.goto(base + "/#/config");
    await sleep(1600);
    await page.addStyleTag({
      content: "onboarding-hint{display:none!important}",
    });
    const q = (s) => page.locator(s).first(),
      click = async (s) => q(s).click();
    if (process.env.BULK) {
      const seed = JSON.parse(fs.readFileSync(process.env.BULK)),
        d = seed.data;
      const proto = Object.values(d.task.entities)[0];
      const store = d.archiveOld.task;
      for (let i = 0; i < archiveSize; i++) {
        const id = "archive-" + i;
        const item = {
          ...proto,
          id,
          title: "已完成 " + i,
          subTaskIds: [],
          notes: "测试数据",
          isDone: true,
          doneOn: Date.now() - i * 5000,
          created: Date.now() - i * 5000 - 100,
        };
        delete item.parentId;
        delete item.dueDay;
        store.ids.push(id);
        store.entities[id] = item;
      }
      await click(
        'mat-tab-header .mat-mdc-tab:has(mat-icon:has-text("cloud_sync"))',
      );
      await sleep(600);
      if (!(await q("file-imex").isVisible()))
        await click(
          'collapsible:has-text("Import/Export") .collapsible-header,collapsible:has-text("Import/Export") .header',
        );
      await q("file-imex input[type=file]").setInputFiles({
        name: "seed.json",
        mimeType: "application/json",
        buffer: Buffer.from(JSON.stringify(seed)),
      });
      await sleep(3500);
      await page.goto(base + "/#/config");
      await page.reload();
      await sleep(1800);
      await page.addStyleTag({
        content: "onboarding-hint{display:none!important}",
      });
    }
    invalid = false;
    await click("button.sync-btn");
    await sleep(450);
    if (await q("text=/Use WebDAV/").isVisible())
      await click("text=/Use WebDAV/");
    await click("formly-field-mat-select mat-select");
    await click('mat-option:has-text("WebDAV")');
    for (const [k, v] of Object.entries({
      baseUrl: base + "/dav",
      userName: "test",
      password: "test",
      syncFolderPath: "/tasks",
    }))
      await q(".e2e-" + k + " input").fill(v);
    await page.getByText("Advanced Config", { exact: true }).last().click();
    await page
      .getByRole("checkbox", { name: /Surgical sync/i })
      .setChecked(true);
    const compression = page
      .getByRole("checkbox", { name: /compress/i })
      .first();
    if (await compression.count())
      await compression.setChecked(!process.env.NO_COMPRESSION);
    await click("mat-dialog-actions button[mat-flat-button]");
    for (const s of ["password", "confirm-password"])
      await q(".e2e-setup-encrypt-" + s).fill(key);
    await click(".e2e-setup-encrypt-submit");
    for (let i = 0; i < 120 && !files.has("/dav/tasks/sync-ops.json"); i++)
      await sleep(250);
    await sleep(remote ? 9000 : 2300);
    console.log([...files.keys()]);
    assert(files.has("/dav/tasks/sync-ops.json"));
    // Model the phone coming back online after the MCP client finishes editing.
    let resume;
    hold = new Promise((resolve) => {
      resume = resolve;
    });
    if (!remote) {
      for (const [filename, v] of Object.entries({
        key,
        token,
        dav: "test",
      }))
        fs.writeFileSync(dir + "/" + filename, v, { mode: 0o600 });
      bridge = cp.spawn(
        process.env.SP_BIN ||
          "target/debug/sp-bridge" +
            (process.platform === "win32" ? ".exe" : ""),
        [],
        {
          stdio: "inherit",
          env: {
            ...process.env,
            SP_URL: base + "/dav/tasks/",
            SP_USER: "test",
            SP_DAV_FILE: dir + "/dav",
            SP_KEY_FILE: dir + "/key",
            SP_TOKEN_FILE: dir + "/token",
            SP_LISTEN: "127.0.0.1:19164",
            SP_CLIENT_ID: "rust-e2e",
            SP_WRITE: "1",
          },
        },
      );
      await sleep(550);
    }
    let seq = 0;
    async function rpc(method, params) {
      const r = await fetch("http://127.0.0.1:19164/mcp", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Accept: "application/json, text/event-stream",
          Authorization: "Bearer " + token,
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: ++seq, method, params }),
      });
      const text = await r.text();
      assert.equal(r.status, 200, text.slice(0, 100));
      const msg = JSON.parse(text);
      if (msg.error) throw Error(JSON.stringify(msg.error));
      return msg.result;
    }
    await rpc("initialize", {
      protocolVersion: "2025-06-18",
      capabilities: {},
      clientInfo: { name: "test", version: "1" },
    });
    const specs = (await rpc("tools/list", {})).tools;
    console.log(
      "tools",
      specs.length,
      "prefix",
      files.get("/dav/tasks/sync-ops.json").body.slice(0, 8),
    );
    async function tool(name, args = {}, fail = false) {
      const r = await rpc("tools/call", {
        name: "sp_" + name,
        arguments: args,
      });
      const val = r.structuredContent || JSON.parse(r.content[0].text);
      if (fail) {
        assert(r.isError && /conflict/.test(val.error));
        return;
      }
      if (r.isError) throw Error(JSON.stringify(val));
      return val;
    }
    let { revision } = await tool("status");
    const initial = revision;
    if (process.env.BULK)
      assert.equal(
        (await tool("history", { query: "已完成" })).result.total,
        archiveSize,
      );
    async function write(name, args) {
      const r = await tool(name, { revision, ...args });
      revision = r.revision;
      return r.id;
    }
    if (!remote) {
      race = true;
      await tool("create_task", { revision, title: "conflict" }, true);
    }
    const pid = await write("create_project", { title: "Rust test" });
    const tag = await write("create_tag", { title: "from-rust" });
    const id = await write("create_task", {
      title: "原始",
      project_id: pid,
      tag_ids: [tag],
    });
    await tool("update_task", { revision: initial, id, title: "stale" }, true);
    await write("update_task", {
      id,
      title: "Rust ➜ SP",
      notes: "日本語 中文",
      due_day: "2027-03-04",
    });
    await write("complete_task", { id });
    const pid2 = await write("create_task", { title: "Parent" });
    const sub = await write("add_subtask", { parent_id: pid2, title: "child" });
    assert.equal((await tool("history", { query: "rust" })).result.total, 1);
    const trash = await write("create_task", { title: "temporary" });
    await write("delete_task", { id: trash, confirm: true });
    const cycle = await write("create_task", {
      title: "weekly",
      due_day: "2027-06-07",
    });
    const rid = await write("create_recurring", {
      id: cycle,
      cycle: "WEEKLY",
      every: 2,
    });
    await write("pause_recurring", { id: rid, paused: true });
    await write("move_task", { id: pid2, project_id: pid });
    await write("complete_task", { id: sub });
    const back = await write("create_task", { title: "reopen" });
    await write("complete_task", { id: back });
    await write("reopen_task", { id: back });
    const archive = await write("create_task", { title: "archive" });
    await write("complete_task", { id: archive });
    await write("archive_task", { id: archive, confirm: true });
    hold = null;
    resume();
    await click("button.sync-btn");
    await sleep(remote ? 9500 : 5200);
    console.log("dialogs", await page.locator("mat-dialog-container").count());
    await page.goto(base + "/#/config");
    await sleep(650);
    await click(
      'mat-tab-header .mat-mdc-tab:has(mat-icon:has-text("cloud_sync"))',
    );
    await sleep(600);
    if (!(await q("file-imex").isVisible()))
      await click(
        'collapsible:has-text("Import/Export") .collapsible-header,collapsible:has-text("Import/Export") .header',
      );
    const dl = page.waitForEvent("download", { timeout: 8000 });
    await click('file-imex button:has(mat-icon:has-text("file_upload"))');
    const d = JSON.parse(fs.readFileSync(await (await dl).path())).data;
    const tasks = d.task.entities;
    console.log(
      "export",
      tasks[id]?.title,
      tasks[id]?.isDone,
      d.project.entities[pid]?.title,
      d.tag.entities[tag]?.title,
      tasks[sub]?.title,
    );
    assert.equal(tasks[id]?.title, "Rust ➜ SP");
    assert.equal(tasks[id].notes, "日本語 中文");
    assert.equal(tasks[id].dueDay, "2027-03-04");
    assert.equal(tasks[id].isDone, true);
    assert(d.project.entities[pid].taskIds.includes(id));
    assert(d.tag.entities[tag].taskIds.includes(id));
    assert.equal(tasks[sub].parentId, pid2);
    assert(tasks[pid2].subTaskIds.includes(sub));
    assert.equal(tasks[trash], undefined);
    assert.equal(tasks[cycle].repeatCfgId, rid);
    assert.equal(d.taskRepeatCfg.entities[rid].isPaused, true);
    assert.equal(tasks[back].isDone, false);
    assert.equal(tasks[sub].projectId, pid);
    assert.equal(tasks[sub].isDone, true);
    assert.equal(tasks[pid2].isDone, false);
    assert.equal(tasks[archive], undefined);
    assert(
      d.archiveYoung.task.entities[archive] ||
        d.archiveOld.task.entities[archive],
    );
    assert(
      !/State validation failed/i.test(await page.locator("body").innerText()),
    );
    assert(!invalid, "SP state validation or repair");
    const status = await tool("status");
    assert.equal((await tool("get_task", { id })).result.task.isDone, true);
    assert.equal(
      (await tool("get_task", { id: archive })).result.task.title,
      "archive",
    );
    assert(!blocked, "SP upload blocked");
    if (process.env.BULK) assert.equal(status.result.archive, archiveSize + 1);
    await page.goto(base + "/#/tag/TODAY/tasks");
    await sleep(900);
    await click("button.tour-addBtn");
    await sleep(500);
    await page.locator("textarea:focus").fill("From official SP");
    await sleep(800);
    await page.keyboard.press("Enter");
    await sleep(550);
    await page.keyboard.press("Escape");
    await sleep(500);
    await click("button.sync-btn");
    for (let i = 0; i < (remote ? 18 : 4); i++) {
      await sleep(900);
      const found = await tool("list_tasks", { query: "From official SP" });
      if (found.result.total === 1) {
        console.log("PASS bidirectional", phoneWrites, status);
        assert(!blocked);
        return;
      }
    }
    throw Error("app task missing");
  } catch (e) {
    console.log(
      e.message.slice(0, 360),
      (await page.locator("body").innerText()).slice(-530),
    );
    process.exitCode = 1;
  } finally {
    bridge?.kill();
    await b.close();
    server.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
