// The shell around the Rust engine. It gathers what Firefox knows, asks the
// engine what to do, does it, and checks that it happened. Policy lives in Rust.
//
// This is an event page: Firefox suspends it when idle, so listeners are
// registered synchronously at the top level and state is kept in storage.

import init, { Ebbtide } from "./pkg/ebbtide_wasm.js";
import * as trace from "./trace.js";

const TICK = "tick";
const AWAY_AFTER_SECONDS = 120;
const PROBE_TIMEOUT = 1000;
const PARALLEL = 5;
const WEB = { origins: ["<all_urls>"] };
/** A discard within this long of asking for it is ours. */
const OURS_MS = 60_000;
/** After Firefox starts, discards are session restore, not strain. */
const SETTLING_MS = 120_000;

let engine;
/** What pages said last time they were asked. For display only. */
const lastProbes = new Map();
/** Tabs we asked Firefox to unload, and when. */
const requested = new Map();
/** Unloaded tabs loading again, and since when. */
const reloading = new Map();
/** Firefox unloads tabs itself when memory runs out on Windows and macOS. */
const backstop = browser.runtime.getPlatformInfo().then(p => p.os === "win" || p.os === "mac", () => false);

// Everything that touches the engine runs in order, after start-up.
let queue = boot();
function serial(fn) {
  const result = queue.then(fn);
  queue = result.catch(e => console.error("ebbtide:", e));
  return result;
}

async function boot() {
  const [local, session, presence] = await Promise.all([
    browser.storage.local.get(["settings", "lastSession"]),
    browser.storage.session.get(["state"]),
    browser.idle.queryState(AWAY_AFTER_SECONDS),
    init({ module_or_path: browser.runtime.getURL("pkg/ebbtide_wasm_bg.wasm") }),
  ]);
  engine = new Ebbtide(
    local.settings && JSON.stringify(local.settings),
    session.state,
    local.lastSession && JSON.stringify(local.lastSession),
    Date.now()
  );
  event({ type: "presence", present: presence === "active" });
  // Not only on install and start-up: neither happens when the add-on is turned
  // off and on again, which clears alarms and menus.
  await ensureAlarm();
  await browser.menus.update("unload-tab", {}).catch(createMenus);
}

// --- engine access ---

function event(e) {
  engine.handle(JSON.stringify(e), Date.now());
  saveSoon();
}

let saveTimer = null;
function saveSoon() {
  saveTimer ??= setTimeout(() => {
    saveTimer = null;
    save().catch(e => console.error("ebbtide: saving", e));
  }, 250);
}

async function save() {
  await Promise.all([
    browser.storage.session.set({ state: engine.state() }),
    browser.storage.local.set({ lastSession: JSON.parse(engine.session()) }),
  ]);
}

const settings = () => JSON.parse(engine.settings());

async function snapshot() {
  const [tabs, collapsed, win] = await Promise.all([
    browser.tabs.query({}),
    browser.tabGroups.query({ collapsed: true }),
    // Rejects when no window is open, as on macOS.
    browser.windows.getLastFocused().catch(() => null),
  ]);
  return {
    tabs,
    collapsedGroups: collapsed.map(g => g.id),
    focusedWindow: win?.focused ? win.id : null,
    backstop: await backstop,
  };
}

function plan(world, trigger, scope) {
  return JSON.parse(
    engine.plan(JSON.stringify(world), JSON.stringify(trigger), JSON.stringify(scope), Date.now())
  ).unload;
}

// --- asking pages ---

function readProbe() {
  const media = [...document.querySelectorAll("video, audio")];
  return {
    unsaved: globalThis.__ebbtide?.unsaved() ?? false,
    pausedMedia: media.some(m => m.paused && !m.ended && m.currentTime > 5),
  };
}

/** Looks for unsaved input and half-watched media, if allowed to. */
async function probe(tabId) {
  const nothing = { unsaved: false, pausedMedia: false };
  let timer;
  const timeout = new Promise(resolve => {
    // A page too busy to answer is not one to pull the rug from.
    timer = setTimeout(resolve, PROBE_TIMEOUT, { unsaved: true, pausedMedia: false });
  });
  const ask = browser.scripting
    .executeScript({
      target: { tabId, allFrames: true },
      func: readProbe,
      injectImmediately: true,
    })
    .then(frames => ({
      unsaved: frames.some(f => f.result?.unsaved),
      pausedMedia: frames.some(f => f.result?.pausedMedia),
    }))
    // Pages Firefox keeps extensions out of, such as addons.mozilla.org.
    .catch(() => nothing);
  const result = await Promise.race([ask, timeout]);
  clearTimeout(timer);
  return result;
}

async function probeAll(ids, probes) {
  await inBatches(ids, async id => {
    probes[id] = await probe(id);
    lastProbes.set(id, probes[id]);
  });
}

async function inBatches(items, fn) {
  for (let i = 0; i < items.length; i += PARALLEL) {
    await Promise.all(items.slice(i, i + PARALLEL).map(fn));
  }
}

// --- unloading ---

/**
 * tabs.discard() resolves even when Firefox declines, for instance because the
 * page has a beforeunload prompt. Only the tab itself says what happened.
 */
async function discard(id) {
  try {
    await browser.tabs.discard(id);
    return (await browser.tabs.get(id)).discarded;
  } catch {
    return false;
  }
}

async function execute(trigger, scope = { kind: "all" }) {
  const world = await snapshot();
  const asked = await browser.permissions.contains(WEB);
  const probes = {};
  let ids = plan({ ...world, probes }, trigger, scope);
  // A probe can disqualify a tab, which lets another into the batch.
  for (let round = 0; asked && round < 4; round++) {
    const unknown = ids.filter(id => !(id in probes));
    if (!unknown.length) break;
    await probeAll(unknown, probes);
    ids = plan({ ...world, probes }, trigger, scope);
  }
  if (asked) ids = ids.filter(id => id in probes);
  if (!ids.length) return { unloaded: [], refused: [] };

  const unloaded = [];
  const refused = [];
  const at = Date.now();
  for (const id of ids) requested.set(id, at);
  await inBatches(ids, async id => {
    ((await discard(id)) ? unloaded : refused).push(id);
  });
  // Tabs that closed or came on screen meanwhile did not refuse.
  const now = new Map((await browser.tabs.query({})).map(t => [t.id, t]));
  const stillThere = refused.filter(id => now.has(id) && !now.get(id).active);
  event({ type: "outcome", unloaded, refused: stillThere });
  if (unloaded.length) {
    await Promise.all([
      browser.storage.session.set({ lastBatch: unloaded }),
      count(trigger.kind === "auto" ? "auto" : "manual", unloaded.length),
    ]);
  }
  await badge();
  return { unloaded, refused: stillThere };
}

async function count(kind, n) {
  const { stats = { auto: 0, manual: 0 } } = await browser.storage.local.get("stats");
  stats[kind] += n;
  await browser.storage.local.set({ stats });
}

const sweepTabs = ids => execute({ kind: "sweep", depth: 5 }, { kind: "tabs", ids });

/** Firefox will not unload a selected tab, so move to the last used one first. */
async function unloadTabs(tabs) {
  const ids = new Set(tabs.map(t => t.id));
  for (const tab of tabs.filter(t => t.active)) {
    const others = await browser.tabs.query({ windowId: tab.windowId, hidden: false });
    const next = others
      .filter(t => !ids.has(t.id))
      .sort((a, b) => a.discarded - b.discarded || b.lastAccessed - a.lastAccessed)[0];
    if (next) await browser.tabs.update(next.id, { active: true });
  }
  return sweepTabs([...ids]);
}

async function wake(ids) {
  for (const id of ids) {
    try {
      const tab = await browser.tabs.get(id);
      if (!tab.discarded) continue;
      event({ type: "woken", tab: id });
      await browser.tabs.reload(id);
    } catch {
      // Closed since.
    }
  }
}

async function badge() {
  const { showBadge } = settings();
  const loaded = showBadge ? await browser.tabs.query({ discarded: false }) : [];
  await Promise.all([
    browser.action.setBadgeText({ text: showBadge ? String(loaded.length) : "" }),
    browser.action.setBadgeBackgroundColor({ color: "#0b3b4a" }),
    browser.action.setBadgeTextColor({ color: "#ffffff" }),
  ]);
}

// --- signs of strain ---

/**
 * How slowly the page on screen has been responding, from probe.js, which
 * runs only with access to pages. A page too busy to answer at all is the
 * clearest sign there is. Nothing on restricted pages, or without access.
 */
async function measureLag() {
  if (!settings().usePressure || !(await browser.permissions.contains(WEB))) return;
  const [tab] = await browser.tabs.query({ active: true, lastFocusedWindow: true });
  if (!tab || tab.discarded) return;
  let timer;
  const timeout = new Promise(resolve => {
    timer = setTimeout(resolve, PROBE_TIMEOUT, PROBE_TIMEOUT);
  });
  const ask = browser.scripting
    .executeScript({ target: { tabId: tab.id }, func: () => globalThis.__ebbtide?.lag?.() ?? null })
    .then(([frame]) => frame?.result ?? null)
    .catch(() => null);
  const ms = await Promise.race([ask, timeout]);
  clearTimeout(timer);
  if (typeof ms === "number" && Number.isFinite(ms)) event({ type: "lag", ms });
}

async function settling() {
  const { startedAt = 0 } = await browser.storage.session.get("startedAt");
  return Date.now() - startedAt < SETTLING_MS;
}

/** A tab was unloaded or loaded again: ours, Firefox's, or a reload to time. */
async function discardChanged(tabId, changed) {
  const now = Date.now();
  if (changed.discarded === true) {
    const ours = now - (requested.get(tabId) ?? -Infinity) < OURS_MS;
    requested.delete(tabId);
    reloading.delete(tabId);
    if (ours || !(await settling())) event({ type: "discarded", tab: tabId, ours });
    await log({ e: "d", tab: tabId, by: ours ? "ebbtide" : "other" });
  } else if (changed.discarded === false) {
    reloading.set(tabId, now);
  }
  if (changed.status === "complete" && reloading.has(tabId)) {
    const ms = now - reloading.get(tabId);
    reloading.delete(tabId);
    event({ type: "reloaded", tab: tabId, ms });
    await log({ e: "r", tab: tabId, ms });
  }
  for (const [id, t] of requested) if (now - t > OURS_MS) requested.delete(id);
}

// --- unsaved-input watcher, only with permission ---

async function watchForms() {
  if (!(await browser.permissions.contains(WEB))) return;
  const [existing] = await browser.scripting.getRegisteredContentScripts({ ids: ["probe"] });
  if (existing) return;
  await browser.scripting.registerContentScripts([
    {
      id: "probe",
      js: ["probe.js"],
      matches: ["<all_urls>"],
      matchOriginAsFallback: true,
      allFrames: true,
      runAt: "document_start",
    },
  ]);
  const open = await browser.tabs.query({ discarded: false });
  await inBatches(open, t =>
    browser.scripting
      .executeScript({
        target: { tabId: t.id, allFrames: true },
        files: ["probe.js"],
        injectImmediately: true,
      })
      .catch(() => {})
  );
}

// --- ticking ---

async function tick() {
  await measureLag();
  await execute({ kind: "auto" });
  await badge();
  await save();
}

async function ensureAlarm() {
  if (!(await browser.alarms.get(TICK))) browser.alarms.create(TICK, { periodInMinutes: 1 });
}

// --- requests from the popup and settings page ---

const requests = {
  async report({ scope = { kind: "all" } }) {
    const world = await snapshot();
    const probes = Object.fromEntries(lastProbes);
    const report = JSON.parse(engine.evaluate(JSON.stringify({ ...world, probes }), Date.now()));
    // Counts for the chosen scope rather than for everything.
    report.sweeps = [1, 2, 3, 4, 5].map(
      depth => plan({ ...world, probes }, { kind: "sweep", depth }, scope).length
    );
    saveSoon();
    const [{ lastBatch = [] }, { stats = { auto: 0, manual: 0 } }, formAccess] = await Promise.all([
      browser.storage.session.get("lastBatch"),
      browser.storage.local.get("stats"),
      browser.permissions.contains(WEB),
    ]);
    const open = new Map(world.tabs.map(t => [t.id, t]));
    return {
      ...report,
      tabs: report.tabs.map(r => {
        const { title, url, favIconUrl, windowId, lastAccessed } = open.get(r.id);
        return { ...r, title, url, favIconUrl, windowId, lastAccessed };
      }),
      undoable: lastBatch.filter(id => open.get(id)?.discarded).length,
      settings: settings(),
      stats,
      formAccess,
    };
  },
  sweep: ({ depth, scope }) => execute({ kind: "sweep", depth }, scope),
  async unload({ id }) {
    return unloadTabs([await browser.tabs.get(id)]);
  },
  wake: ({ id }) => wake([id]),
  async undo() {
    const { lastBatch = [] } = await browser.storage.session.get("lastBatch");
    await browser.storage.session.remove("lastBatch");
    await wake(lastBatch);
  },
  lock: ({ id, locked }) => event({ type: "lock", tab: id, locked }),
  getSettings: () => settings(),
  setSettings: ({ settings: s }) => saveSettings(s),
  keepSite: ({ host, keep }) => keepSite(host, keep),
  traceStatus: () => trace.status(),
  traceSet: ({ on }) => trace.setEnabled(on === true),
  traceExport: () => trace.exportAll(),
  traceClear: () => trace.clear(),
};

async function saveSettings(s) {
  const applied = JSON.parse(engine.setSettings(JSON.stringify(s)));
  await browser.storage.local.set({ settings: applied });
  await badge();
  return applied;
}

async function keepSite(host, keep) {
  const s = settings();
  s.rules = s.rules.filter(r => r.pattern !== host);
  if (keep) s.rules.push({ pattern: host, action: { kind: "keep" } });
  return saveSettings(s);
}

// --- menus ---

const MENUS = {
  "unload-tab": ["Unload tab", unloadTabs],
  "unload-others": [
    "Unload other tabs in window",
    ([tab]) => execute({ kind: "sweep", depth: 4 }, { kind: "window", id: tab.windowId }),
  ],
  "unload-group": [
    "Unload tab group",
    ([tab]) => execute({ kind: "sweep", depth: 4 }, { kind: "group", id: tab.groupId }),
  ],
  "lock-tab": ["Keep this tab loaded", tabs => tabs.forEach(t => event({ type: "lock", tab: t.id, locked: true }))],
  "unlock-tab": ["Stop keeping this tab loaded", tabs => tabs.forEach(t => event({ type: "lock", tab: t.id, locked: false }))],
  "keep-site": [
    "Never unload this site",
    ([tab]) => {
      const { protocol, hostname } = new URL(tab.url);
      if (protocol.startsWith("http")) return keepSite(hostname, true);
    },
  ],
};

async function createMenus() {
  await browser.menus.removeAll();
  for (const [id, [title]] of Object.entries(MENUS)) {
    browser.menus.create({ id, title, contexts: ["tab"] });
  }
}

/** The whole selection, when the clicked tab is part of it. */
async function selection(tab) {
  if (!tab.highlighted) return [tab];
  return browser.tabs.query({ windowId: tab.windowId, highlighted: true });
}

// --- listeners ---

browser.runtime.onInstalled.addListener(() =>
  serial(async () => {
    await createMenus();
    await watchForms();
    await badge();
  })
);
// Wakes the page, so that boot() runs. Firefox numbers tabs afresh at start-up,
// so the browsing log needs a new snapshot.
browser.runtime.onStartup.addListener(() =>
  serial(async () => {
    await browser.storage.session.set({ startedAt: Date.now() });
    await badge();
    await trace.snapshot();
  })
);

browser.alarms.onAlarm.addListener(a => a.name === TICK && serial(tick));

browser.tabs.onActivated.addListener(({ tabId, previousTabId }) =>
  serial(async () => {
    event({ type: "activated", tab: tabId, previous: previousTabId ?? null });
    await log({ e: "a", tab: tabId });
  })
);
browser.tabs.onCreated.addListener(tab =>
  serial(async () => {
    if (!(await trace.enabled())) return;
    if (tab.incognito) return void privateTabs.add(tab.id);
    await trace.record({ e: "o", tab: tab.id, opener: tab.openerTabId ?? null, site: await trace.site(tab.url) });
  })
);
browser.tabs.onRemoved.addListener(tabId =>
  serial(async () => {
    lastProbes.delete(tabId);
    event({ type: "removed", tab: tabId });
    lastSite.delete(tabId);
    await log({ e: "c", tab: tabId });
    privateTabs.delete(tabId);
  })
);
browser.tabs.onUpdated.addListener(
  (tabId, changed) =>
    serial(() => {
      if (changed.url) {
        lastProbes.delete(tabId);
        event({ type: "navigated", tab: tabId });
      }
      if ("audible" in changed) event({ type: "audible", tab: tabId });
    }),
  { properties: ["url", "audible"] }
);
/** Last site logged per tab, so moving within a site isn't logged. */
const lastSite = new Map();
/** Tabs in private windows, which are never logged. */
const privateTabs = new Set();
async function log(event) {
  if (!(await trace.enabled())) return;
  if (privateTabs.has(event.tab)) return;
  const tab = await browser.tabs.get(event.tab).catch(() => null);
  if (tab?.incognito) return void privateTabs.add(event.tab);
  await trace.record(event);
}
browser.tabs.onUpdated.addListener(
  (tabId, changed) =>
    serial(async () => {
      await discardChanged(tabId, changed);
      if (changed.url && (await trace.enabled())) {
        const site = await trace.site(changed.url);
        if (site !== lastSite.get(tabId)) await log({ e: "n", tab: tabId, site });
        lastSite.set(tabId, site);
      }
    }),
  { properties: ["discarded", "status", "url"] }
);
browser.windows.onFocusChanged.addListener(() =>
  serial(async () => {
    engine.evaluate(JSON.stringify(await snapshot()), Date.now());
    saveSoon();
  })
);

browser.idle.setDetectionInterval(AWAY_AFTER_SECONDS);
browser.idle.onStateChanged.addListener(state =>
  serial(async () => {
    event({ type: "presence", present: state === "active" });
    await trace.record({ e: "p", present: state === "active" });
  })
);

browser.permissions.onAdded.addListener(() => serial(watchForms));

browser.menus.onShown.addListener((info, tab) =>
  serial(async () => {
    if (!info.contexts.includes("tab") || !tab) return;
    const report = JSON.parse(engine.evaluate(JSON.stringify(await snapshot()), Date.now()));
    const locked = report.tabs.find(t => t.id === tab.id)?.locked ?? false;
    await Promise.all([
      browser.menus.update("lock-tab", { visible: !locked }),
      browser.menus.update("unlock-tab", { visible: locked }),
      browser.menus.update("unload-group", { visible: tab.groupId >= 0 }),
    ]);
    browser.menus.refresh();
  })
);
browser.menus.onClicked.addListener((info, tab) =>
  serial(async () => MENUS[info.menuItemId]?.[1](await selection(tab)))
);

browser.commands.onCommand.addListener((name, tab) =>
  serial(async () => {
    if (name === "sweep") return execute({ kind: "sweep", depth: 3 });
    if (name === "unload-current" && tab) return unloadTabs([tab]);
  })
);

browser.runtime.onMessage.addListener((message, sender) => {
  // Content scripts never message us; only our own pages may.
  if (!sender.url?.startsWith(browser.runtime.getURL(""))) return;
  if (!Object.hasOwn(requests, message?.cmd)) return;
  return serial(() => requests[message.cmd](message));
});
