export const LEVELS = ["active", "warm", "cool", "cold", "stale", "unloaded"];

/** Keys match `Protection` in crates/core/src/protect.rs. */
export const PROTECTIONS = {
  "on-screen": "on screen",
  audible: "playing sound",
  sharing: "using camera, microphone or screen",
  private: "private window",
  "not-web": "Firefox page",
  "opted-out": "opted out by another extension",
  locked: "kept by you",
  "keep-rule": "site kept by you",
  "unsaved-input": "unsaved input",
  refused: "Firefox declined to unload it",
  pinned: "pinned",
  "recently-audible": "was playing sound",
  "paused-media": "media paused partway",
  pdf: "PDF",
  attention: "wants attention",
  loading: "still loading",
};
export const HARD = new Set([
  "on-screen", "audible", "sharing", "private", "not-web", "opted-out", "locked", "keep-rule", "unsaved-input",
]);

export const send = (cmd, args = {}) => browser.runtime.sendMessage({ cmd, ...args });

export function duration(ms) {
  const m = Math.ceil(ms / 60000);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return h < 24 ? `${h}h ${m % 60 ? `${m % 60}m` : ""}`.trim() : `${Math.round(h / 24)} days`;
}

export function ago(t) {
  if (!t) return "a while ago";
  const ms = Date.now() - t;
  return ms < 60000 ? "just now" : `${duration(ms)} ago`;
}
