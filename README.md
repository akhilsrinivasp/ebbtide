# Ebbtide

Memory management for Firefox. Ebbtide grades every tab by how you actually use
it and unloads the ones you have left behind. The policy engine is Rust,
compiled to WebAssembly; a thin JavaScript layer talks to Firefox.

Unloaded tabs stay in the tab strip and reload when you click them.

## How a tab is judged

**Levels.** A background tab has an *allowance* of time. The share it has spent
sets its level.

| Level | Share spent | |
|---|---|---|
| Active | – | On screen, including both halves of a split view |
| Warm | under 25%, or under 10 minutes idle | |
| Cool | 25–60% | |
| Cold | 60–100% | |
| Stale | 100% | Unloaded by the timer |
| Unloaded | – | |

**Time.** Gentle, Balanced and Maximum start from 6, 4 and 2 hours, as Chrome's
Memory Saver does. Custom is whatever you set. Time away from the computer or
asleep counts at a quarter, so lunch doesn't empty your window.

**Sessions.** Thirty minutes without browsing starts a new session. Tabs used in
this one last 1.5×; from the third session back, each step shrinks the rest.

**Activity.** The allowance also stretches with revisits (up to 2×), time spent
viewing (up to 1.5×), and being in the working set: the same group as the tab on
screen, or linked to it by opener (2×). It shrinks for tabs never viewed (0.75×)
and collapsed groups (0.5×). The total stays within 0.25× to 4×. Selecting a tab
for under two seconds doesn't count as using it.

**Memory pressure.** With the companion below, tabs go after 20 minutes idle when
the system reports raised pressure (yellow in Activity Monitor; 30 for the working
set), and after 10 when it is critical (red). Without it, Ebbtide cannot see
pressure, and the popup says so.

**Limits.** You can also cap how many tabs stay loaded. The coldest go first.

## Unloading by level

The popup unloads by depth, across all windows, one window or one session:

1. **Skim**: stale
2. **Ebb**: cold and stale
3. **Low tide**: cool and colder (Alt+Shift+E)
4. **Drain**: every unprotected background tab
5. **Seabed**: also pinned tabs, PDFs and paused media

Alt+Shift+U unloads the current tab. The tab context menu has more.

## Protection

Never unloaded: tabs on screen, playing sound, using the camera, microphone or
screen, or private; tabs and sites you keep; tabs with unsaved input; and pages
Firefox says would prompt before leaving.

Only Seabed (or unloading that one tab yourself) takes: pinned tabs, tabs that
just stopped playing, media paused partway, PDFs, tabs asking for attention, and
tabs still loading.

Firefox's `tabs.discard()` reports success even when it declines. Ebbtide checks
every tab afterwards and backs off, from 30 minutes up, from ones that refused.

## Permissions and privacy

Nothing leaves your computer. There is no telemetry and no network access.

- **Required**: tabs, tab groups, menus, storage, alarms, idle state, scripting.
- **Optional, all sites**: detects unsaved input and paused media. A small script
  notes *which* fields you typed in, not what you typed.
- **Optional, native messaging**: talks to the memory companion.

**Browsing log (off unless you turn it on).** In settings you can keep a log of
when you open, switch to, close and unload tabs, when you are away, and how long
reloads take. Sites are stored as codes: a hash of the host name with a random
secret that stays in the browser. No addresses, titles or page content are
stored. The log stays in Firefox until you export it, and deleting it deletes
the secret too. It is for testing unloading policies on real browsing:

```sh
cargo run --release -p ebbtide-core --example tidesim -- --replay ebbtide-log-2026-12-03.json
```

## Build

Needs Rust 1.87+ with `rustup target add wasm32-unknown-unknown`, and:

```sh
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh --package
```

Then open `about:debugging#/runtime/this-firefox`, choose **Load Temporary
Add-on** and pick `dist/extension/manifest.json`. Temporary add-ons last until
Firefox restarts. Installing for good needs signing by
[addons.mozilla.org](https://addons.mozilla.org/developers/) (unlisted works),
or Developer Edition with `xpinstall.signatures.required` off.

### Memory companion (optional)

Extensions can't read memory use. This small Rust program can; Firefox starts it
once a minute, and it exits after answering. macOS and Linux:

```sh
cargo install --path crates/host --locked
ebbtide-host install
```

Then press **Connect** in settings. `ebbtide-host uninstall` unregisters it.

To submit to Mozilla: `scripts/sign.sh listed` or `unlisted`. Reviewers' build
steps are in [BUILD.md](BUILD.md).

## Test

```sh
cargo test --workspace
./scripts/build.sh && cd tests/e2e && npm ci && npm test   # drives a real Firefox
cargo run --release -p ebbtide-core --example tidesim      # compares policies on synthetic browsing
```

## Layout

- `crates/core`: the policy engine. No clock, no I/O, fully unit-tested.
  `market.rs` is an experimental policy, and `examples/tidesim.rs` compares
  policies on synthetic or logged browsing.
- `crates/wasm`: JSON binding for the extension.
- `crates/host`: the native companion.
- `extension`: background page, popup and settings. `trace.js` is the browsing log.
- `tests/e2e`: end-to-end tests.

## Limits

- Discarding is the only lever Firefox gives extensions; there is no freezing
  API. "Levels" therefore choose *which* tabs unload, not how deeply each does.
- Muted Picture-in-Picture and receive-only WebRTC without sound are invisible to
  extensions. Keep those tabs, or add a site rule.
- Some Firefox versions don't dim the icons of tabs unloaded by extensions (bug 2000401).
- Per-tab "Keep" lasts until Firefox restarts. Site rules are permanent.

## Sources

- Chromium [`memory_saver_mode_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc) (timings, revisit caps) and [`discard_eligibility_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) (protections)
- Firefox [`TabUnloader.sys.mjs`](https://searchfox.org/firefox-main/source/browser/components/tabbrowser/TabUnloader.sys.mjs) (10-minute minimum, never-unload list) and its [documentation](https://firefox-source-docs.mozilla.org/browser/tabunloader/)

Reimplemented from observed behaviour; no code was copied.

## License

MIT
