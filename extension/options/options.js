import { send } from "../common.js";

const WEB = { origins: ["<all_urls>"] };
const NATIVE = { permissions: ["nativeMessaging"] };
const $ = id => document.getElementById(id);
const form = $("form");
let settings;

function fill() {
  for (const input of form.querySelectorAll("[name]")) {
    if (input.name === "awayPercent") input.value = Math.round(settings.awayWeight * 100);
    else if (input.type === "radio") input.checked = settings.mode === input.value;
    else if (input.type === "checkbox") input.checked = settings[input.name];
    else input.value = settings[input.name];
  }
  $("custom").hidden = settings.mode !== "custom";
  $("rules").replaceChildren(...settings.rules.map(ruleRow));
}

function ruleRow(rule) {
  const row = document.createElement("div");
  row.className = "rule";
  const name = document.createElement("span");
  name.textContent = rule.pattern;
  const action = document.createElement("span");
  action.className = "dim";
  action.textContent = rule.action.kind === "keep" ? "never unload" : `after ${rule.action.minutes} min`;
  const remove = document.createElement("button");
  remove.type = "button";
  remove.textContent = "Remove";
  remove.setAttribute("aria-label", `Remove ${rule.pattern}`);
  remove.addEventListener("click", () => save({ rules: settings.rules.filter(r => r !== rule) }));
  row.append(name, action, remove);
  return row;
}

async function save(change) {
  try {
    settings = await send("setSettings", { settings: { ...settings, ...change } });
    say("Saved");
    return true;
  } catch (e) {
    say(`Not saved: ${e.message ?? e}`);
    return false;
  } finally {
    fill();
  }
}

let timer;
function say(text) {
  $("status").textContent = text;
  clearTimeout(timer);
  timer = setTimeout(() => ($("status").textContent = ""), 2500);
}

form.addEventListener("submit", e => e.preventDefault());
form.addEventListener("change", ({ target: t }) => {
  if (!t.name) return;
  if (t.type === "number" && !t.validity.valid) t.value = Math.min(t.max, Math.max(t.min, Math.round(t.valueAsNumber) || 0));
  if (t.type === "number" && t.value === "") return fill();
  if (t.name === "awayPercent") save({ awayWeight: t.valueAsNumber / 100 });
  else if (t.type === "checkbox") save({ [t.name]: t.checked }).then(showAccess);
  else if (t.type === "number") save({ [t.name]: t.valueAsNumber });
  else save({ [t.name]: t.value });
});

$("kind").addEventListener("change", () => ($("minutes-wrap").hidden = $("kind").value !== "after"));
async function addRule() {
  const pattern = $("pattern").value.trim();
  const minutes = $("minutes").valueAsNumber || 15;
  const action = $("kind").value === "keep" ? { kind: "keep" } : { kind: "after", minutes };
  if (!pattern) return $("pattern").focus();
  const before = JSON.stringify(settings.rules);
  if (!(await save({ rules: [...settings.rules, { pattern, action }] }))) return;
  if (JSON.stringify(settings.rules) === before) say("That site isn't valid, or is already listed");
  else $("pattern").value = "";
}
$("add").addEventListener("click", addRule);
$("pattern").addEventListener("keydown", e => e.key === "Enter" && addRule());

// Permission prompts must be opened directly by the click.
$("web").querySelector("button").addEventListener("click", async () => {
  await browser.permissions.request(WEB);
  showAccess();
});
$("native").querySelector("button").addEventListener("click", async () => {
  if (await browser.permissions.request(NATIVE)) showAccess();
});

async function showAccess() {
  $("web").hidden = await browser.permissions.contains(WEB);
  const native = await browser.permissions.contains(NATIVE);
  $("native").hidden = native;
  if (!native || !settings.usePressure) return void ($("memory").textContent = "");
  $("memory").textContent = "Connecting…";
  const m = await send("memory");
  $("memory").textContent = m
    ? `Connected. Pressure is ${m.pressure}.`
    : "Allowed, but the companion isn't answering. Is it installed?";
}

$("export").addEventListener("click", () => {
  const url = URL.createObjectURL(new Blob([JSON.stringify(settings, null, 2)], { type: "application/json" }));
  const a = Object.assign(document.createElement("a"), { href: url, download: "ebbtide-settings.json" });
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
});
$("import").addEventListener("click", () => $("file").click());
$("file").addEventListener("change", async () => {
  const [file] = $("file").files;
  $("file").value = "";
  if (!file) return;
  try {
    await save(JSON.parse(await file.text()));
  } catch {
    say("That file isn't valid settings");
  }
});

// --- browsing log ---

function showTrace({ on, count, since }) {
  $("trace-on").checked = on;
  const days = since ? Math.max(1, Math.round((Date.now() - since) / 86_400_000)) : 0;
  $("trace-status").textContent = count
    ? `${count.toLocaleString()} events over ${days} ${days === 1 ? "day" : "days"}${on ? "" : ", paused"}.`
    : on ? "Recording. Nothing yet." : "";
  $("trace-export").disabled = $("trace-clear").disabled = !count;
}
$("trace-on").addEventListener("change", async e => {
  e.stopPropagation();
  showTrace(await send("traceSet", { on: e.target.checked }));
});
$("trace-export").addEventListener("click", async () => {
  const log = await send("traceExport");
  const url = URL.createObjectURL(new Blob([JSON.stringify(log)], { type: "application/json" }));
  const day = new Date().toISOString().slice(0, 10);
  const a = Object.assign(document.createElement("a"), { href: url, download: `ebbtide-log-${day}.json` });
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
});
$("trace-clear").addEventListener("click", async () => {
  if (!confirm("Delete the browsing log? This can't be undone.")) return;
  showTrace(await send("traceClear"));
  say("Log deleted");
});
send("traceStatus").then(showTrace);

const report = await send("report");
settings = report.settings;
$("stats").textContent = `${report.stats.auto + report.stats.manual} tabs unloaded so far, ${report.stats.auto} of them automatically.`;
fill();
showAccess();
