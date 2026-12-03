// Runs in pages only if you allow access to pages. It remembers which fields
// you typed in, never what you typed, and how quickly the page responds while
// on screen: timings only, never what was clicked or typed. It sends nothing
// anywhere: the background page asks before unloading a tab whether there is
// unsaved input, and once a minute how slow the page on screen has been.
"use strict";

if (!globalThis.__ebbtide) {
  const edited = new Set();

  const field = e => {
    const target = e.composedPath()[0];
    if (target instanceof HTMLInputElement) {
      const ignored = ["password", "search", "hidden", "checkbox", "radio", "range"];
      return ignored.includes(target.type) ? null : target;
    }
    if (target instanceof HTMLTextAreaElement) return target;
    let el = target instanceof Element ? target : target?.parentElement;
    while (el?.parentElement?.isContentEditable) el = el.parentElement;
    return el?.isContentEditable ? el : null;
  };
  const isEmpty = el => !(("value" in el ? el.value : el.textContent) ?? "").trim();

  // Responsiveness, in the top frame while visible: how late a half-second
  // timer fires, and how long input waits before the page starts handling it.
  // Both grow when the computer is short of memory and swapping.
  const delays = [];
  const MAX_DELAYS = 600;
  const note = ms => {
    delays.push(ms);
    if (delays.length > MAX_DELAYS) delays.splice(0, delays.length - MAX_DELAYS);
  };
  if (window === top) {
    let due = 0;
    setInterval(() => {
      const now = performance.now();
      const visible = document.visibilityState === "visible";
      if (visible && due) note(Math.max(0, now - due));
      due = visible ? now + 500 : 0;
    }, 500);
    try {
      new PerformanceObserver(list => {
        for (const e of list.getEntries()) note(Math.max(0, e.processingStart - e.startTime));
      }).observe({ type: "event", durationThreshold: 16 });
    } catch {
      // Event Timing is missing; the timer alone will do.
    }
  }

  addEventListener(
    "input",
    e => {
      if (!e.isTrusted) return;
      const el = field(e);
      if (el) edited.add(el);
    },
    true
  );
  addEventListener(
    "submit",
    e => {
      for (const el of edited) if (e.target.contains(el)) edited.delete(el);
    },
    true
  );

  globalThis.__ebbtide = {
    /** The 90th-percentile delay since last asked, in ms, or null with too few. */
    lag() {
      const seen = delays.splice(0).sort((a, b) => a - b);
      return seen.length < 5 ? null : seen[Math.floor(seen.length * 0.9)];
    },
    unsaved() {
      // Gone from the page, or emptied (a chat message that was sent).
      for (const el of edited) if (!el.isConnected || isEmpty(el)) edited.delete(el);
      return edited.size > 0;
    },
  };
}
