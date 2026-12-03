import { ago, duration, LEVELS, PROTECTIONS, HARD, send } from "../common.js";

const DEPTHS = [
  ["Skim", "Stale tabs: the ones the timer is about to take anyway."],
  ["Ebb", "Cold and stale tabs: more than 60% of their time is gone."],
  ["Low tide", "Cool, cold and stale tabs. Keeps what you have been using lately."],
  ["Drain", "Every background tab that isn't protected."],
  ["Seabed", "Also pinned tabs, PDFs and paused media. Never calls, sound, unsaved input, or tabs and sites you keep."],
];

const $ = id => document.getElementById(id);
let depth = 3;
let scope = { kind: "all" };
let report;

try {
  depth = Number(localStorage.depth) || 3;
  $("group").value = localStorage.group || "level";
} catch {}
const remember = (k, v) => { try { localStorage[k] = v; } catch {} };

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}
const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

async function refresh() {
  report = await send("report", { scope });
  render();
}

function render() {
  $("loaded").textContent = report.loaded;
  $("of").textContent = `loaded of ${plural(report.tabs.length, "tab")}`;
  renderStrip();
  renderStrain();
  renderScopes();
  renderDepths();
  $("undo").hidden = !report.undoable;
  $("undo").textContent = `Reload last ${report.undoable}`;
  renderTabs();
}

function renderStrip() {
  const counts = LEVELS.map(l => [l, report.tabs.filter(t => t.level === l).length]).filter(([, n]) => n);
  $("strip").replaceChildren(
    ...counts.map(([l, n]) => {
      const s = el("span", { className: l, title: `${n} ${l}` });
      s.style.flexGrow = n;
      return s;
    })
  );
  $("strip").setAttribute("aria-label", counts.map(([l, n]) => `${n} ${l}`).join(", "));
}

function renderStrain() {
  const s = report.strain;
  const on = report.settings.usePressure;
  // Without page access or Firefox's own unloader, strain can't be seen. Say so.
  $("connect").hidden = !on || report.formAccess || s.backstop;
  $("connect").textContent = "Allow access to pages to notice slowdowns";
  // The price eases off slowly after a slowdown; speak only while it bites.
  $("strain").hidden = !on || !s.pricedOut;
  $("strain").classList.add("alert");
  $("strain").textContent = `Firefox is struggling: unloading ${plural(s.pricedOut, "tab")} you're least likely to need`;
}

const sessionName = (id, i) =>
  id === 0 ? "Before that" : i === 0 ? "This session" : `Session ${ago(report.sessions.find(s => s.id === id)?.lastActivity)}`;

function sessionsInUse() {
  const known = report.sessions.map(s => s.id);
  // Anything older than the oldest session kept counts as before.
  const of = t => (known.includes(t.session) ? t.session : 0);
  const used = new Set(report.tabs.map(of));
  return { of, ids: [...known, 0].filter(id => used.has(id)), name: id => sessionName(id, known.indexOf(id)) };
}

function renderScopes() {
  const { ids, name } = sessionsInUse();
  const options = [["all windows", { kind: "all" }], ["this window", { kind: "window", id: windowId }]];
  for (const id of ids) options.push([name(id).toLowerCase(), { kind: "session", id }]);
  const current = JSON.stringify(scope);
  $("scope").replaceChildren(
    ...options.map(([label, s]) => el("option", { value: JSON.stringify(s), textContent: label, selected: JSON.stringify(s) === current }))
  );
}

function renderDepths() {
  if (!$("depths").children.length) {
    $("depths").append(...DEPTHS.map(([name], i) => {
      const b = el("button", { type: "button" }, el("b"), el("small", { textContent: name }));
      b.setAttribute("role", "radio");
      b.addEventListener("click", () => choose(i + 1));
      return b;
    }));
  }
  [...$("depths").children].forEach((b, i) => {
    const on = i + 1 === depth;
    b.setAttribute("aria-checked", on);
    b.setAttribute("aria-label", `${DEPTHS[i][0]}, ${plural(report.sweeps[i], "tab")}`);
    b.tabIndex = on ? 0 : -1;
    b.firstChild.textContent = report.sweeps[i];
  });
  const n = report.sweeps[depth - 1];
  $("what").textContent = DEPTHS[depth - 1][1];
  $("go").disabled = !n;
  $("go").textContent = n ? `Unload ${plural(n, "tab")}` : "Nothing to unload";
}

function choose(n) {
  depth = n;
  remember("depth", n);
  renderDepths();
}

function reason(t) {
  if (t.level === "unloaded") return `${t.host || "unloaded"} · used ${ago(t.usedAt)}`;
  if (t.level === "active") return "on screen";
  const p = t.protections.find(p => HARD.has(p)) ?? t.protections[0];
  if (p) return PROTECTIONS[p];
  if (report.settings.mode === "off") return `used ${ago(t.usedAt)}`;
  if (t.pricedOut) return "unloads next: Firefox is struggling";
  const due = t.dueIn ? `unloads after ${duration(t.dueIn)} more` : "unloads next";
  return `${due}${t.workingSet ? " · working set" : ""}`;
}

function renderTabs() {
  const by = $("group").value;
  let groups;
  const tabs = [...report.tabs].sort((a, b) => b.usedAt - a.usedAt);
  if (by === "session") {
    const { of, ids, name } = sessionsInUse();
    groups = ids.map(id => [name(id), "", tabs.filter(t => of(t) === id)]);
  } else if (by === "site") {
    const hosts = Map.groupBy(tabs, t => t.host || "Firefox pages");
    groups = [...hosts].sort((a, b) => b[1].length - a[1].length).map(([h, ts]) => [h, "", ts]);
  } else {
    groups = LEVELS.map(l => [l[0].toUpperCase() + l.slice(1), l, tabs.filter(t => t.level === l)]);
  }
  const nodes = [];
  for (const [name, level, list] of groups) {
    if (!list.length) continue;
    const h = el("h2", { className: level });
    if (level) h.append(el("i"));
    h.append(name, " ", el("span", { className: "dim", textContent: list.length }));
    nodes.push(h, ...list.map(tabRow));
  }
  $("tabs").replaceChildren(...nodes);
}

function tabRow(t) {
  // Only inline icons: fetching one would tell the site you looked.
  const icon = t.favIconUrl?.startsWith("data:")
    ? el("img", { className: "icon", src: t.favIconUrl, alt: "" })
    : el("span", { className: "icon", textContent: (t.protections.includes("not-web") ? "" : t.host).replace(/^www\./, "")[0] ?? "·" });
  const text = el("button", { className: "text", title: t.url },
    el("span", { className: "title", textContent: t.title || t.url }),
    el("span", { className: "dim", textContent: reason(t) }));
  text.addEventListener("click", async () => {
    await browser.tabs.update(t.id, { active: true });
    await browser.windows.update(t.windowId, { focused: true });
    window.close();
  });
  const act = (label, fn) => {
    const b = el("button", { className: "act", textContent: label });
    b.setAttribute("aria-label", `${label}: ${t.title}`);
    b.addEventListener("click", () => busy(fn));
    return b;
  };
  const row = el("div", { className: `tab ${t.level}` }, icon, text);
  row.append(act(t.locked ? "Release" : "Keep", () => send("lock", { id: t.id, locked: !t.locked })));
  if (t.level === "unloaded") row.append(act("Load", () => send("wake", { id: t.id })));
  else if (!t.protections.some(p => HARD.has(p) && p !== "on-screen"))
    row.append(act("Unload", async () => say(await send("unload", { id: t.id }))));
  return row;
}

function say({ unloaded, refused }) {
  $("status").textContent =
    (unloaded.length ? `Unloaded ${plural(unloaded.length, "tab")}.` : "Nothing unloaded.") +
    (refused.length ? ` Firefox kept ${refused.length}, probably for unsaved changes.` : "");
}

async function busy(fn) {
  document.body.inert = true;
  try {
    await fn();
    await refresh();
  } catch (e) {
    $("status").textContent = `Something went wrong: ${e.message}`;
  } finally {
    document.body.inert = false;
  }
}

$("go").addEventListener("click", () => busy(async () => say(await send("sweep", { depth, scope }))));
$("undo").addEventListener("click", () => busy(() => send("undo")));
$("scope").addEventListener("change", () => busy(async () => { scope = JSON.parse($("scope").value); }));
$("group").addEventListener("change", () => { remember("group", $("group").value); renderTabs(); });
for (const id of ["settings", "connect"]) {
  $(id).addEventListener("click", () => { browser.runtime.openOptionsPage(); window.close(); });
}
$("depths").addEventListener("keydown", e => {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
  if (!step) return;
  e.preventDefault();
  choose(Math.min(5, Math.max(1, depth + step)));
  $("depths").children[depth - 1].focus();
});

const windowId = (await browser.windows.getCurrent()).id;
await refresh();
