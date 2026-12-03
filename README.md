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

**When Firefox struggles.** Firefox doesn't tell extensions how much memory it
uses, so Ebbtide watches for the signs: the page on screen responding slowly
(needs access to pages), and, on Windows and macOS, Firefox unloading tabs itself
because memory ran out. Either raises a "price" on keeping tabs loaded. Each tab
bids the chance you return within the hour, learned from the gaps between your
past visits, times how long that site takes to reload (doubled for the working
set). Tabs bidding under the price unload early, cheapest first; the price falls
back once things are responsive again. The minimum time and protections still
apply. The price adjusts to each computer by itself: no thresholds to set.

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
- **Optional, all sites**: detects unsaved input and paused media, and notices
  slow pages. A small script notes *which* fields you typed in, not what you
  typed, and how long the page on screen takes to respond, not what you did.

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
  `market.rs` prices memory from signs of strain and learns return chances;
  `examples/tidesim.rs` compares policies on synthetic or logged browsing.
- `crates/wasm`: JSON binding for the extension.
- `extension`: background page, popup and settings. `trace.js` is the browsing log.
- `tests/e2e`: end-to-end tests.

## Limits

- Discarding is the only lever Firefox gives extensions; there is no freezing
  API. "Levels" therefore choose *which* tabs unload, not how deeply each does.
- Muted Picture-in-Picture and receive-only WebRTC without sound are invisible to
  extensions. Keep those tabs, or add a site rule.
- Some Firefox versions don't dim the icons of tabs unloaded by extensions (bug 2000401).
- Per-tab "Keep" lasts until Firefox restarts. Site rules are permanent.

### Unloading when Firefox struggles: known gaps (0.2.0)

- **Validated in simulation only.** The policy was tuned and compared on
  synthetic browsing in `tidesim` and checked end to end in Firefox, but not yet
  on real browsing logs. The lag targets (80 ms where Firefox's own unloader
  backs it up, 30 ms where it doesn't) are reasoned estimates, not measured on
  many machines. Turn on the browsing log and replay it to help.
- **Learning resets when Firefox restarts.** Return habits and reload times are
  kept in session memory, and Firefox numbers tabs afresh at each start, so the
  "when do you come back to this tab" model only learns within one run.
- **Linux without page access sees no strain.** Firefox's own low-memory
  unloader is off by default on Linux, so slow pages are the only signal there,
  and noticing them needs access to pages. Without it only the timer unloads.
- **Discards by hand look like Firefox running short.** Unloading a tab from
  Firefox's tab menu or another extension is indistinguishable from Firefox's own
  low-memory unloading, and raises the price once; it eases back within minutes.
- **A page can make itself slow.** A page on screen that busy-loops on purpose
  raises the price, so other idle tabs unload sooner. It cannot unload protected
  tabs or tabs inside the minimum time, and unloaded tabs reload on click.
- **Every tab counts the same.** Extensions can't see per-tab memory, so a heavy
  tab and a light one free "one tab" each; simulation puts the cost at about 4%
  more reload waiting than knowing true sizes.
- **The end-to-end lag test proves lag is measured**, while the causal link from
  lag to unloading is proven in the unit tests (`crates/core/tests/policy.rs`).

## Sources

- Chromium [`memory_saver_mode_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc) (timings, revisit caps) and [`discard_eligibility_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) (protections)
- Firefox [`TabUnloader.sys.mjs`](https://searchfox.org/firefox-main/source/browser/components/tabbrowser/TabUnloader.sys.mjs) (10-minute minimum, never-unload list) and its [documentation](https://firefox-source-docs.mozilla.org/browser/tabunloader/)

Reimplemented from observed behaviour; no code was copied.

## Contributing

Bug reports, browsing logs and pull requests are welcome; see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT
