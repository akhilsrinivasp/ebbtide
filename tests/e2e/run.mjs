// Needs the companion built too: cargo build -p ebbtide-host
// Drives the built extension in a real, throwaway Firefox profile.
//   ../../scripts/build.sh && npm ci && npm test
// FIREFOX points at a Firefox binary, if not the default one.
import assert from "node:assert/strict";
import http from "node:http";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { Builder, By, until } from "selenium-webdriver";
import firefox from "selenium-webdriver/firefox.js";

const ID = "ebbtide@akhilsrinivasp.github.io";
const UUID = "0b7e1de0-1de0-4b1e-a11d-e6b71de00001";
const EXT = `moz-extension://${UUID}`;
const root = new URL("../../", import.meta.url).pathname;
const shots = process.env.SHOTS;

const pages = {
  "/plain": "<title>plain</title><p>hello",
  "/form": "<title>form</title><input id=i><textarea id=t></textarea>",
  "/guard": "<title>guard</title><input id=i><script>guard=true;addEventListener('beforeunload',e=>guard&&e.preventDefault())</script>",
};
// About 40 MB of touched memory.
pages["/heavy"] = "<title>heavy</title><script>data = new Uint8Array(40 << 20).fill(1)</script>";
const server = http.createServer((q, r) => {
  r.setHeader("content-type", "text/html");
  r.end(pages[new URL(q.url, "http://x").pathname] ?? "<title>page</title>page");
});
await new Promise(r => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

const options = new firefox.Options()
  .setPreference("extensions.webextensions.uuids", JSON.stringify({ [ID]: UUID }))
  // Optional permissions are granted without a doorhanger.
  .setPreference("extensions.webextOptionalPermissionPrompts", false)
  .setPreference("extensions.background.idle.timeout", 30000)
  .setPreference("dom.disable_beforeunload", false)
  // Scrollbars that take up space, as with a mouse on macOS.
  .setPreference("ui.useOverlayScrollbars", 0)
  .setPreference("extensions.openPopupWithoutUserGesture.enabled", true)
  .addArguments("-headless", "--width=1200", "--height=900");
if (process.env.FIREFOX) options.setBinary(process.env.FIREFOX);
const d = await new Builder().forBrowser("firefox").setFirefoxOptions(options)
  // Lets one test suspend the background page.
  .setFirefoxService(new firefox.ServiceBuilder().addArguments("--allow-system-access")).build();

/** Runs an async function in an extension page, where the APIs are. */
let home;
async function ext(fn, ...args) {
  await d.switchTo().window(home);
  const [ok, value] = await d.executeAsyncScript(
    `const done = arguments[arguments.length - 1];
     const send = (cmd, a = {}) => browser.runtime.sendMessage({ cmd, ...a });
     (${fn})(...[...arguments].slice(0, -1)).then(v => done([true, v ?? null]), e => done([false, String(e)]));`,
    ...args
  );
  if (!ok) throw new Error(value);
  return value;
}
const report = scope => ext(async s => browser.runtime.sendMessage({ cmd: "report", scope: s ?? undefined }), scope ?? null);
const sweep = (depth, scope) => ext(async (depth, scope) => browser.runtime.sendMessage({ cmd: "sweep", depth, scope: scope ?? undefined }), depth, scope ?? null);
const discarded = id => ext(async id => (await browser.tabs.get(id)).discarded, id);
const set = change => ext(async c => browser.runtime.sendMessage({ cmd: "setSettings", settings: { ...(await browser.runtime.sendMessage({ cmd: "getSettings" })), ...c } }), change);
const closeOthers = () => ext(async () => {
  const me = await browser.tabs.getCurrent();
  await browser.tabs.update(me.id, { active: true });
  await browser.tabs.remove((await browser.tabs.query({})).filter(t => t.id !== me.id).map(t => t.id));
});
/** Runs a function body in Firefox's own context; `done` ends it. */
async function chrome(body, ...args) {
  await d.setContext(firefox.Context.CHROME);
  try {
    return await d.executeAsyncScript(`const done = arguments[arguments.length - 1]; ${body}`, ...args);
  } finally {
    await d.setContext(firefox.Context.CONTENT);
  }
}
const sleep = ms => new Promise(r => setTimeout(r, ms));

/** Opens a page with WebDriver and returns its handle and tab id. */
async function open(path) {
  await d.switchTo().window(home);
  await d.switchTo().newWindow("tab");
  const handle = await d.getWindowHandle();
  await d.get(base + path);
  const id = await ext(async url => (await browser.tabs.query({})).filter(t => t.url === url).at(-1).id, base + path);
  return { handle, id };
}
const back = () => ext(async () => void (await browser.tabs.update((await browser.tabs.getCurrent()).id, { active: true })));
async function shot(name) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  writeFileSync(`${shots}/${name}.png`, await d.takeScreenshot(), "base64");
}

let failed = 0;
async function test(name, fn) {
  try {
    await fn();
    console.log(`ok   ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}\n     ${e.stack}`);
  }
  await closeOthers();
}

try {
  await d.installAddon(root + "dist/extension", true);
  await sleep(1500);
  await d.switchTo().newWindow("tab");
  await d.get(`${EXT}/options/options.html`);
  home = await d.getWindowHandle();
  await closeOthers();
  console.log((await d.getCapabilities()).getBrowserVersion());

  await test("the engine starts and grades tabs", async () => {
    const { id } = await open("/plain?a");
    await back();
    const r = await report();
    assert.equal(r.tabs.find(t => t.id === id).level, "warm");
    assert.equal(r.settings.mode, "balanced");
  });

  await test("drain unloads background tabs, and undo reloads them", async () => {
    const ids = [];
    for (const p of ["/plain?1", "/plain?2", "/plain?3"]) ids.push((await open(p)).id);
    await back();
    assert.deepEqual((await sweep(1)).unloaded, []);
    const r = await sweep(4);
    assert.deepEqual(r.unloaded.sort(), ids.sort());
    for (const id of ids) assert.equal(await discarded(id), true);
    assert.equal((await report()).undoable, 3);
    await ext(async () => browser.runtime.sendMessage({ cmd: "undo" }));
    await sleep(500);
    for (const id of ids) assert.equal(await discarded(id), false);
  });

  await test("a beforeunload prompt is reported as a refusal, not a success", async () => {
    const { handle, id } = await open("/guard");
    await d.switchTo().window(handle);
    await d.findElement(By.id("i")).sendKeys("draft");
    await back();
    const r = await sweep(4);
    assert.equal(await discarded(id), false);
    assert.deepEqual(r, { unloaded: [], refused: [id] });
    assert.ok((await report()).tabs.find(t => t.id === id).protections.includes("refused"));
    // Or closing it would wait on the prompt.
    await d.switchTo().window(handle);
    await d.executeScript("window.guard = false");
  });

  await test("keep and pin protect; only seabed takes a pinned tab", async () => {
    const a = await open("/plain?k");
    const b = await open("/plain?p");
    await back();
    await ext(async (a, b) => {
      await browser.runtime.sendMessage({ cmd: "lock", id: a, locked: true });
      await browser.tabs.update(b, { pinned: true });
    }, a.id, b.id);
    assert.deepEqual((await sweep(4)).unloaded, []);
    assert.deepEqual((await sweep(5)).unloaded, [b.id]);
    assert.equal(await discarded(a.id), false);
  });

  await test("site rules: keep, and settings are validated", async () => {
    const { id } = await open("/plain?r");
    await back();
    const s = await set({ batch: 9999, rules: [{ pattern: "http://127.0.0.1/", action: { kind: "keep" } }] });
    assert.equal(s.batch, 50);
    assert.deepEqual(s.rules.map(r => r.pattern), ["127.0.0.1"]);
    assert.deepEqual((await sweep(5)).unloaded, []);
    assert.equal(await discarded(id), false);
    await set({ batch: 5, rules: [] });
  });

  await test("sweeps can be scoped to a session and a window", async () => {
    const { id } = await open("/plain?s");
    await back();
    const r = await report();
    const session = r.tabs.find(t => t.id === id).session;
    assert.equal((await sweep(4, { kind: "session", id: session + 50 })).unloaded.length, 0);
    assert.equal((await sweep(4, { kind: "window", id: 99999 })).unloaded.length, 0);
    assert.deepEqual((await sweep(4, { kind: "session", id: session })).unloaded, [id]);
  });

  await test("the current tab can be unloaded: focus moves first", async () => {
    const { id } = await open("/plain?c");
    await ext(async id => browser.tabs.update(id, { active: true }), id);
    const r = await ext(async id => browser.runtime.sendMessage({ cmd: "unload", id }), id);
    assert.deepEqual(r.unloaded, [id]);
    assert.equal(await discarded(id), true);
  });

  await test("unsaved input is found, and sent or cleared input is not", async () => {
    // Grant host access as the doorhanger would; a click supplies the gesture.
    await d.switchTo().window(home);
    await d.get(`${EXT}/options/options.html`);
    const button = await d.wait(until.elementLocated(By.css("#web button")), 5000);
    await d.wait(until.elementIsVisible(button), 5000);
    await button.click();
    await d.wait(until.elementIsNotVisible(button), 5000);
    await sleep(500);
    const dirty = await open("/form?dirty");
    await d.switchTo().window(dirty.handle);
    await d.findElement(By.id("t")).sendKeys("a long message");
    const cleared = await open("/form?cleared");
    await d.switchTo().window(cleared.handle);
    await d.findElement(By.id("t")).sendKeys("sent");
    await d.executeScript("document.getElementById('t').value = ''");
    await back();
    const r = await sweep(5);
    assert.deepEqual(r.unloaded, [cleared.id]);
    assert.equal(await discarded(dirty.id), false);
    assert.ok((await report()).tabs.find(t => t.id === dirty.id).protections.includes("unsaved-input"));
  });

  await test("the timer unloads by itself, and state survives suspension", async () => {
    await set({ awayWeight: 1, rules: [{ pattern: "127.0.0.1", action: { kind: "after", minutes: 1 } }] });
    const { id } = await open("/plain?auto");
    await back();
    await ext(async id => browser.runtime.sendMessage({ cmd: "lock", id, locked: false }), id);
    const before = (await report()).tabs.find(t => t.id === id).usedAt;
    await sleep(1000);
    // Suspend the event page, as Firefox does when it has been idle.
    await d.setContext(firefox.Context.CHROME);
    const suspended = await d.executeAsyncScript(
      `const done = arguments[arguments.length - 1];
       const ext = WebExtensionPolicy.getByID(arguments[0]).extension;
       ext.terminateBackground({ ignoreDevToolsAttached: true }).then(() => done(ext.backgroundState), e => done(String(e)));`,
      ID
    );
    await d.setContext(firefox.Context.CONTENT);
    assert.match(String(suspended), /stopped/);
    assert.equal((await report()).tabs.find(t => t.id === id).usedAt, before);
    const deadline = Date.now() + 150_000;
    while (!(await discarded(id))) {
      assert.ok(Date.now() < deadline, "not unloaded in time");
      await sleep(5000);
    }
    assert.equal((await ext(async () => browser.runtime.sendMessage({ cmd: "report" }))).stats.auto, 1);
    await set({ rules: [] });
  });

  await test("turning the add-on off and on keeps the timer and menus", async () => {
    await d.switchTo().window(home);
    await d.switchTo().newWindow("tab");
    const next = await d.getWindowHandle();
    await chrome(
      `const { AddonManager } = ChromeUtils.importESModule("resource://gre/modules/AddonManager.sys.mjs");
       AddonManager.getAddonByID(arguments[0]).then(async a => { await a.disable(); await a.enable(); }).then(done, done);`,
      ID
    );
    await sleep(2000);
    // Disabling closed the extension's own tab.
    await d.switchTo().window(next);
    await d.get(`${EXT}/options/options.html`);
    home = next;
    await report();
    assert.deepEqual(await ext(async () => (await browser.alarms.getAll()).map(a => a.name)), ["tick"]);
    const menus = await ext(async () => browser.menus.update("unload-tab", {}).then(() => "ok", String));
    assert.equal(menus, "ok");
  });

  await test("the companion reports memory, and yellow and red unload sooner", async () => {
    // Point this Firefox alone at a temporary manifest; nothing is installed.
    const dir = mkdtempSync(tmpdir() + "/ebbtide-");
    mkdirSync(dir + "/NativeMessagingHosts");
    const use = path =>
      writeFileSync(
        dir + "/NativeMessagingHosts/ebbtide_host.json",
        JSON.stringify({ name: "ebbtide_host", description: "test", path, type: "stdio", allowed_extensions: [ID] })
      );
    await chrome(
      `const f = Cc["@mozilla.org/file/local;1"].createInstance(Ci.nsIFile);
       f.initWithPath(arguments[0]);
       try { Services.dirsvc.undefine("XREUserNativeManifests"); } catch {}
       Services.dirsvc.set("XREUserNativeManifests", f);
       done();`,
      dir
    );
    const real = root + "target/debug/ebbtide-host";
    assert.ok(existsSync(real), "cargo build -p ebbtide-host first");
    use(real);
    await d.switchTo().window(home);
    await d.get(`${EXT}/popup/popup.html`);
    const connect = await d.wait(until.elementLocated(By.css("#connect:not([hidden])")), 5000);
    assert.equal(await connect.getText(), "Memory pressure not connected");
    await d.get(`${EXT}/options/options.html`);
    const button = await d.wait(until.elementLocated(By.css("#native button")), 5000);
    await d.wait(until.elementIsVisible(button), 5000);
    await button.click();
    await d.wait(until.elementTextContains(d.findElement(By.id("memory")), "Connected."), 8000);
    const m = (await report()).memory;
    console.log(`     companion: ${JSON.stringify(m)}`);
    assert.ok(m.browser > 100 * 2 ** 20 && m.browserProcesses > 1 && m.available < m.total);

    for (const pressure of ["elevated", "critical"]) {
      const stub = `${dir}/stub-${pressure}`;
      writeFileSync(
        stub,
        `#!${process.execPath}
const b = Buffer.from(JSON.stringify({ total: 2, available: 1, browser: 1, browserProcesses: 1, pressure: "${pressure}" }));
const n = Buffer.alloc(4); n.writeUInt32LE(b.length);
process.stdin.once("data", () => process.stdout.write(Buffer.concat([n, b]), () => process.exit()));
`,
        { mode: 0o755 }
      );
      use(stub);
      // Balanced would wait hours.
      // Count time the same whether or not anyone is at this machine.
      await set({ mode: "balanced", minInactiveMinutes: 1, pressureMinutes: 1, awayWeight: 1 });
      const { id } = await open(`/plain?${pressure}`);
      await back();
      const deadline = Date.now() + 200_000;
      while (!(await discarded(id))) {
        if (Date.now() > deadline) {
          const r = await report();
          const state = JSON.stringify({ memory: r.memory, tab: r.tabs.find(t => t.id === id) });
          assert.fail(`not unloaded under ${pressure}: ${state}`);
        }
        await sleep(5000);
      }
      assert.equal((await report()).pressure, pressure);
    }

    // A companion that hangs costs one timeout, not the whole extension.
    const hung = `${dir}/stub-hung`;
    writeFileSync(hung, `#!${process.execPath}\nprocess.stdin.resume();\nsetInterval(() => {}, 1000);\n`, { mode: 0o755 });
    use(hung);
    const started = Date.now();
    assert.equal(await ext(async () => browser.runtime.sendMessage({ cmd: "memory" })), null);
    await report();
    assert.ok(Date.now() - started < 15_000);
    await set({ minInactiveMinutes: 10, pressureMinutes: 20, awayWeight: 0.25, usePressure: false });
  });

  await test("unloading gives memory back", async () => {
    /** Memory of Firefox's content processes, in MB. */
    const used = async () => {
      await d.setContext(firefox.Context.CHROME);
      const bytes = await d.executeAsyncScript(`const done = arguments[arguments.length - 1];
        ChromeUtils.requestProcInfo().then(i => done(i.children.reduce((n, c) => n + c.memory, 0)));`);
      await d.setContext(firefox.Context.CONTENT);
      return Math.round(bytes / 2 ** 20);
    };
    for (let i = 0; i < 8; i++) await open(`/heavy?${i}`);
    await back();
    const before = await used();
    assert.equal((await sweep(4)).unloaded.length, 8);
    await sleep(8000);
    const after = await used();
    console.log(`     ${before} MB -> ${after} MB, 8 tabs holding 320 MB`);
    assert.ok(before - after > 250);
  });

  await test("the popup works", async () => {
    const demo = [];
    for (const p of ["/plain?x", "/form?y", "/plain?z", "/plain?w"]) demo.push(await open(p));
    await back();
    await ext(async (a, b) => {
      await browser.tabs.update(a, { pinned: true });
      await browser.runtime.sendMessage({ cmd: "unload", id: b });
    }, demo[0].id, demo[3].id);
    await d.switchTo().window(home);
    await d.get(`${EXT}/popup/popup.html`);
    await d.wait(until.elementLocated(By.css(".tab")), 5000);
    await shot("popup");
    const drain = await d.findElement(By.css("#depths button:nth-child(4)"));
    assert.equal(await drain.getAttribute("aria-label"), "Drain, 2 tabs");
    await drain.click();
    await d.findElement(By.id("go")).click();
    await d.wait(until.elementTextContains(d.findElement(By.id("status")), "Unloaded 2 tabs"), 5000);
    for (const by of ["session", "site"]) {
      await d.findElement(By.css(`#group option[value=${by}]`)).click();
      assert.ok((await d.findElements(By.css(".tab"))).length >= 5);
    }
  });

  await test("the toolbar popup never scrolls sideways", async () => {
    await ext(async url => {
      for (let i = 0; i < 25; i++) await browser.tabs.create({ url: `${url}/plain?long-title-${i}`, active: false });
    }, base);
    const size = await ext(async () => {
      await browser.action.openPopup();
      for (let i = 0; i < 50; i++) {
        await new Promise(r => setTimeout(r, 100));
        const [view] = browser.extension.getViews({ type: "popup" });
        if (view?.document.querySelectorAll(".tab").length >= 25) break;
      }
      await new Promise(r => setTimeout(r, 1000));
      const [view] = browser.extension.getViews({ type: "popup" });
      const doc = view.document.documentElement;
      const list = view.document.getElementById("tabs");
      const edge = Math.max(...[...view.document.querySelectorAll("button, select")].map(e => e.getBoundingClientRect().right));
      const r = {
        page: [doc.scrollWidth, doc.clientWidth], inner: [view.innerWidth, view.innerHeight],
        pageHeight: [doc.scrollHeight, doc.clientHeight],
        list: [list.scrollWidth, list.clientWidth, list.scrollHeight, list.clientHeight], edge,
      };
      view.close();
      return r;
    });
    console.log(`     ${JSON.stringify(size)}`);
    assert.ok(size.page[0] <= size.page[1], "the page is wider than its view");
    assert.ok(size.list[0] <= size.list[1], "the list is wider than its view");
    assert.ok(size.edge <= size.page[1], "a control is cut off");
    assert.ok(size.list[2] > size.list[3], "the list scrolls");
    assert.ok(size.pageHeight[0] <= size.pageHeight[1], "the page itself does not");
  });

  await test("the browsing log records tab use, tells our unloads from others, and stores no addresses", async () => {
    const send = (cmd, a = {}) => ext(async (cmd, a) => browser.runtime.sendMessage({ cmd, ...a }), cmd, a);
    assert.equal((await send("traceStatus")).on, false);
    const started = await send("traceSet", { on: true });
    assert.equal(started.on, true);
    assert.ok(started.count >= 1, "a snapshot is taken on enabling");
    const a = await open("/plain?log1");
    const b = await open("/plain?log2");
    const c = await open("/plain?log3");
    await back();
    const ours = await sweep(4, { kind: "tabs", ids: [a.id, b.id] });
    assert.deepEqual(ours.unloaded.sort(), [a.id, b.id].sort());
    // Not through Ebbtide's own unloading: stands in for Firefox's unloader.
    await ext(async id => browser.tabs.discard(id), c.id);
    await sleep(300);
    await ext(async id => browser.tabs.update(id, { active: true }), a.id);
    for (let i = 0; i < 50 && (await ext(async id => (await browser.tabs.get(id)).status, a.id)) !== "complete"; i++) await sleep(100);
    await sleep(300);
    const log = await send("traceExport");
    assert.equal(log.format, "ebbtide-trace");
    const of = (kind, tab) => log.events.filter(e => e.e === kind && (tab === undefined || e.tab === tab));
    assert.ok(of("s").length >= 1, "snapshot");
    for (const t of [a, b, c]) assert.ok(of("o", t.id).length === 1, `opened ${t.id}`);
    assert.deepEqual(of("d", a.id).map(e => e.by), ["ebbtide"]);
    assert.deepEqual(of("d", b.id).map(e => e.by), ["ebbtide"]);
    assert.deepEqual(of("d", c.id).map(e => e.by), ["other"]);
    assert.ok(of("a", a.id).length >= 1, "selected");
    const reload = of("r", a.id);
    assert.equal(reload.length, 1, "a reload after unloading is timed");
    assert.ok(reload[0].ms >= 0 && reload[0].ms < 30000);
    const codes = new Set([a, b, c].map(t => of("n", t.id).at(-1)?.site));
    assert.equal(codes.size, 1, "one site, one code");
    assert.match([...codes][0], /^[0-9a-f]{10}$/);
    const text = JSON.stringify(log);
    // TRACE_OUT saves the export, to check that tidesim --replay reads it.
    if (process.env.TRACE_OUT) writeFileSync(process.env.TRACE_OUT, text);
    for (const leak of ["127.0.0.1", "plain", "log1", "http"]) assert.ok(!text.includes(leak), `the log contains "${leak}"`);
    const cleared = await send("traceClear");
    assert.ok(cleared.count <= 1, "only a fresh snapshot is left");
    assert.equal((await send("traceSet", { on: false })).on, false);
    const before = (await send("traceStatus")).count;
    await open("/plain?log4");
    await back();
    assert.equal((await send("traceStatus")).count, before, "nothing is recorded while off");
  });

  await test("the settings page saves and reloads", async () => {
    await d.switchTo().window(home);
    await d.get(`${EXT}/options/options.html`);
    await d.wait(until.elementLocated(By.css("[value=balanced]:checked")), 5000);
    await d.findElement(By.css("[value=maximum]")).click();
    await d.findElement(By.id("pattern")).sendKeys("https://Mail.Example.com/");
    await d.findElement(By.id("add")).click();
    await d.wait(until.elementLocated(By.css(".rule")), 5000);
    await shot("options");
    await d.navigate().refresh();
    await d.wait(until.elementLocated(By.css("[value=maximum]:checked")), 5000);
    const rule = await d.findElement(By.css(".rule span")).getText();
    assert.equal(rule, "mail.example.com");
  });
} finally {
  await d.quit();
  server.close();
}
process.exit(failed ? 1 : 0);
