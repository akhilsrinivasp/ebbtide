// An opt-in log of how tabs are used, for replaying through the policy
// simulator (crates/core/examples/tidesim.rs). It stays in this browser until
// you export it yourself.
//
// What is stored: times, Firefox's tab numbers, and a short code per site. The
// code is a hash of the host name with a random secret that never leaves the
// browser, so the same site gets the same code within one log, but the codes
// cannot be turned back into sites. No addresses, titles or page content.
//
// Events, one object each, `t` in ms since 1970:
//   s  snapshot: every open tab (on enabling, and at each browser start,
//      where Firefox numbers tabs afresh)
//   o  tab opened            a  tab selected         c  tab closed
//   n  tab moved to another site
//   d  tab unloaded; `by` is "ebbtide" when we asked, else "other": Firefox's
//      own low-memory unloader, its context menu, or another extension
//   r  an unloaded tab finished loading again; `ms` is how long it took
//   p  presence: whether the person is at the computer

export const FORMAT = "ebbtide-trace";
const VERSION = 1;
const CHUNK = 2000;
const MAX_EVENTS = 200_000;
const FLUSH_MS = 2000;
/** How long after asking for a discard we still claim it as ours. */
const OURS_MS = 60_000;

let on = null;
let buffer = [];
let timer = null;
let writing = Promise.resolve();
let secret = null;
const codes = new Map();
const ours = new Map();
const reloading = new Map();

export async function enabled() {
  if (on === null) on = (await browser.storage.local.get("traceOn")).traceOn === true;
  return on;
}

async function key() {
  if (secret) return secret;
  let { traceSecret } = await browser.storage.local.get("traceSecret");
  if (!traceSecret) {
    traceSecret = [...crypto.getRandomValues(new Uint8Array(16))].map(b => b.toString(16).padStart(2, "0")).join("");
    await browser.storage.local.set({ traceSecret });
  }
  return (secret = traceSecret);
}

/** A short, stable code for the page's site, or "-" for non-web pages. */
export async function site(url) {
  let host;
  try {
    const u = new URL(url);
    if (!u.protocol.startsWith("http")) return "-";
    host = u.hostname;
  } catch {
    return "-";
  }
  if (codes.has(host)) return codes.get(host);
  const data = new TextEncoder().encode(`${await key()}:${host}`);
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  const code = [...hash.slice(0, 5)].map(b => b.toString(16).padStart(2, "0")).join("");
  codes.set(host, code);
  return code;
}

export async function record(event) {
  if (!(await enabled())) return;
  buffer.push({ t: Date.now(), ...event });
  timer ??= setTimeout(() => {
    timer = null;
    flush().catch(e => console.error("ebbtide: trace", e));
  }, FLUSH_MS);
}

/** Appends buffered events to storage, in chunks, dropping the oldest past the cap. */
export function flush() {
  writing = writing.then(async () => {
    if (!buffer.length) return;
    const events = buffer;
    buffer = [];
    const { traceMeta: meta = { first: 0, next: 0, count: 0 } } = await browser.storage.local.get("traceMeta");
    let last = meta.next - 1;
    let chunk = last >= meta.first ? (await browser.storage.local.get(`trace:${last}`))[`trace:${last}`] ?? [] : [];
    if (last < meta.first || chunk.length >= CHUNK) {
      last = meta.next;
      chunk = [];
    }
    const writes = {};
    for (const e of events) {
      if (chunk.length >= CHUNK) {
        writes[`trace:${last}`] = chunk;
        last++;
        chunk = [];
      }
      chunk.push(e);
    }
    writes[`trace:${last}`] = chunk;
    meta.next = last + 1;
    meta.count += events.length;
    meta.since ??= events[0].t;
    const drop = [];
    while (meta.count > MAX_EVENTS && meta.first < last) {
      const old = (await browser.storage.local.get(`trace:${meta.first}`))[`trace:${meta.first}`] ?? [];
      meta.count -= old.length;
      drop.push(`trace:${meta.first}`);
      meta.first++;
      meta.since = null;
    }
    if (meta.since === null) {
      meta.since = ((await browser.storage.local.get(`trace:${meta.first}`))[`trace:${meta.first}`] ?? writes[`trace:${meta.first}`] ?? [])[0]?.t;
    }
    await browser.storage.local.set({ ...writes, traceMeta: meta });
    if (drop.length) await browser.storage.local.remove(drop);
  });
  return writing;
}

export async function snapshot() {
  if (!(await enabled())) return;
  const tabs = await browser.tabs.query({});
  const list = [];
  for (const t of tabs) {
    list.push({
      tab: t.id,
      site: await site(t.url),
      discarded: t.discarded,
      active: t.active,
      last: t.lastAccessed ?? null,
    });
  }
  await record({ e: "s", tabs: list });
}

/** Notes that we are about to unload these tabs, so their discards count as ours. */
export function claim(ids) {
  const now = Date.now();
  for (const id of ids) ours.set(id, now);
}

/** A tab's `discarded` or `status` changed. */
export async function changed(tabId, change) {
  if (!(await enabled())) return;
  const now = Date.now();
  if (change.discarded === true) {
    const asked = ours.get(tabId);
    ours.delete(tabId);
    reloading.delete(tabId);
    await record({ e: "d", tab: tabId, by: asked && now - asked < OURS_MS ? "ebbtide" : "other" });
  } else if (change.discarded === false) {
    reloading.set(tabId, now);
  }
  if (change.status === "complete" && reloading.has(tabId)) {
    await record({ e: "r", tab: tabId, ms: now - reloading.get(tabId) });
    reloading.delete(tabId);
  }
  for (const [id, t] of ours) if (now - t > OURS_MS) ours.delete(id);
}

export async function setEnabled(value) {
  if (value) {
    on = true;
    await browser.storage.local.set({ traceOn: true });
    await snapshot();
  } else {
    await flush();
    on = false;
    await browser.storage.local.set({ traceOn: false });
  }
  return status();
}

export async function status() {
  await flush();
  const { traceMeta: meta } = await browser.storage.local.get("traceMeta");
  return { on: await enabled(), count: meta?.count ?? 0, since: meta?.since ?? null };
}

export async function exportAll() {
  await flush();
  const { traceMeta: meta } = await browser.storage.local.get("traceMeta");
  const events = [];
  if (meta) {
    const keys = [];
    for (let i = meta.first; i < meta.next; i++) keys.push(`trace:${i}`);
    const chunks = await browser.storage.local.get(keys);
    for (const k of keys) events.push(...(chunks[k] ?? []));
  }
  return { format: FORMAT, version: VERSION, exported: Date.now(), events };
}

/** Deletes the log and its secret, so a new log's codes can't be matched to the old one's. */
export async function clear() {
  await flush();
  const { traceMeta: meta } = await browser.storage.local.get("traceMeta");
  const keys = ["traceMeta", "traceSecret"];
  if (meta) for (let i = meta.first; i < meta.next; i++) keys.push(`trace:${i}`);
  await browser.storage.local.remove(keys);
  secret = null;
  codes.clear();
  if (await enabled()) await snapshot();
  return status();
}
