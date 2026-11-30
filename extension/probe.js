// Runs in pages only if you turn on unsaved-input protection. It remembers which
// fields you typed in, never what you typed, and sends nothing anywhere: the
// background page asks one yes-or-no question right before unloading a tab.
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
    unsaved() {
      // Gone from the page, or emptied (a chat message that was sent).
      for (const el of edited) if (!el.isConnected || isEmpty(el)) edited.delete(el);
      return edited.size > 0;
    },
  };
}
