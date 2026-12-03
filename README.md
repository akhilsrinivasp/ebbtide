# Ebbtide

**Tab unloading for Firefox that learns how you browse.** Ebbtide grades every
tab by how you actually use it and unloads the ones you've left behind. When
Firefox starts to struggle, it unloads sooner, starting with the tabs you're
least likely to come back to.

Unloaded tabs stay in the tab strip and reload when you click them.

- **Judges tabs by use, not just age.** Revisits, time spent reading, sessions,
  tab groups and the tab on screen all count.
- **Notices when Firefox struggles, with no helper program.** Firefox doesn't
  tell extensions how much memory it uses, so Ebbtide watches for the signs
  instead and adjusts to each computer by itself. No thresholds to set.
- **Careful.** It never touches tabs playing sound, on a call, with unsaved
  input, or on sites you keep.
- **Private.** Nothing leaves your computer. No telemetry, no network access.

The engine is written in Rust and compiled to WebAssembly; a thin JavaScript
layer talks to Firefox.

> **Status: 0.2.1, work in progress.** The way Ebbtide reacts when Firefox
> struggles is new in this release and so far tested on simulated browsing.
> [Real browsing logs](https://github.com/akhilsrinivasp/ebbtide/issues/1) are
> the most useful thing you can contribute.

## How it works

### Levels

Each background tab has an *allowance* of idle time. How much of it the tab has
used sets its level:

| Level | Allowance used | |
|---|---|---|
| Active | – | On screen, including both halves of a split view |
| Warm | under 25%, or idle less than the minimum (10 minutes by default) | |
| Cool | 25–60% | |
| Cold | 60–100% | |
| Stale | 100% | Unloaded by the timer |
| Unloaded | – | |

### The allowance

- **Timing mode.** Gentle, Balanced and Maximum start from 6, 4 and 2 hours,
  like Chrome's Memory Saver. Custom is whatever you set.
- **Time away counts less.** Time away from the computer, or asleep, counts at a
  quarter, so lunch doesn't empty your window.
- **Sessions.** Thirty minutes without browsing starts a new session. Tabs used
  in the current session last 1.5× longer, tabs from the one before get the
  normal allowance, and each older session shortens it by 0.6×.
- **Activity.** Revisits stretch the allowance (up to 2×), and so does time spent
  viewing (up to 1.5×) and being in the *working set*: the same tab group as the
  tab on screen, or opened from it (2×). Tabs never viewed get 0.75×, collapsed
  groups 0.5×. The total stays between 0.25× and 4×. Selecting a tab for under
  two seconds doesn't count as using it.
- **Cap.** Optionally, cap how many tabs stay loaded. The coldest go first.

### When Firefox struggles

Firefox doesn't tell extensions how much memory it uses, so Ebbtide watches for
two signs instead:

1. **The page on screen responding slowly:** timers firing late, and clicks and
   key presses waiting to be handled. This needs access to pages.
2. **Firefox unloading tabs itself** because memory ran out. Firefox does this
   on Windows and macOS.

Either sign raises a *price* on keeping tabs loaded. Each tab bids to stay
loaded: the chance you'll come back to it within the hour (learned from the gaps
between your past visits) times how long that site takes to reload (doubled for
the working set). Tabs that bid less than the price unload early, the cheapest
first, and the price eases off once pages respond normally again.

Because the price follows how Firefox responds rather than fixed memory
thresholds, nothing needs tuning per computer; in simulation the same settings
held up on both the 6 GB and 24 GB machines it models. The minimum idle time and
every protection still apply, and you can turn this off in settings.

## Using it

The popup unloads by depth, across all windows, one window or one session:

1. **Skim**: stale tabs
2. **Ebb**: cold and stale
3. **Low tide**: cool and colder (Alt+Shift+E)
4. **Drain**: every unprotected background tab
5. **Seabed**: also pinned tabs, PDFs and paused media

Alt+Shift+U unloads the current tab, and the tab context menu has more. The
popup can reload the last batch it unloaded.

## What's protected

**Never unloaded:** tabs on screen, playing sound, using the camera, microphone
or screen, or in private windows; tabs and sites you keep; tabs with unsaved
input; and pages that would ask before leaving.

**Only by Seabed or by hand:** pinned tabs, tabs that just stopped playing,
media paused partway, PDFs, tabs asking for attention, and tabs still loading.

Firefox's `tabs.discard()` reports success even when it declines, so Ebbtide
checks every tab afterwards and backs off from ones that refused (from 30
minutes up).

## Privacy and permissions

Nothing leaves your computer. There is no telemetry and no network access.

- **Required:** tabs, tab groups, menus, storage, alarms, idle state, scripting.
- **Optional, access to all sites:** finds unsaved input and paused media, and
  notices slow pages. A small script notes *which* fields you typed in, never
  what you typed, and how long the page on screen takes to respond, never what
  you did there.

**Browsing log (off unless you turn it on).** Settings can keep a log of when
you open, switch to, close and unload tabs, when you're away, and how long
reloads take, for testing unloading policies on real browsing. Sites are stored
as codes: a hash of the host name with a random secret that stays in the
browser. No addresses, titles or page content, and nothing from private windows.
The log stays in Firefox until you export it, and deleting it deletes the secret
too.

## Build and run

Needs Rust 1.87+ with the `wasm32-unknown-unknown` target:

```sh
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh
```

Open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on**
and pick `dist/extension/manifest.json`. Temporary add-ons last until Firefox
restarts; to keep it, sign it at
[addons.mozilla.org](https://addons.mozilla.org/developers/) (unlisted works) or
use Developer Edition with `xpinstall.signatures.required` off.

Testing, the policy simulator and the code layout are in
[CONTRIBUTING.md](CONTRIBUTING.md). Reviewers' build steps are in
[BUILD.md](BUILD.md); `scripts/sign.sh listed|unlisted` submits to Mozilla.

## Limits

- Unloading is the only lever Firefox gives extensions; there is no way to
  freeze a tab. Levels choose *which* tabs unload, not how deeply.
- Muted Picture-in-Picture and receive-only WebRTC without sound are invisible
  to extensions. Keep those tabs, or add a site rule.
- Some Firefox versions don't dim the icons of tabs unloaded by extensions
  (bug 2000401).
- "Keep" on a single tab lasts until Firefox restarts; site rules are permanent.

Known gaps in how Ebbtide reacts when Firefox struggles, and ideas for closing
them, are [open issues](https://github.com/akhilsrinivasp/ebbtide/issues).

## Sources

- Chromium [`memory_saver_mode_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc) (timings, revisit caps) and [`discard_eligibility_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) (protections)
- Firefox [`TabUnloader.sys.mjs`](https://searchfox.org/firefox-main/source/browser/components/tabbrowser/TabUnloader.sys.mjs) (10-minute minimum, never-unload list) and its [documentation](https://firefox-source-docs.mozilla.org/browser/tabunloader/)
- Pricing and bidding: Kelly, Maulloo and Tan, "Rate control for communication networks: shadow prices, proportional fairness and stability" (1998); Cao and Irani, "Cost-aware WWW proxy caching algorithms" (1997)

Reimplemented from observed behaviour; no code was copied.

## Contributing

Bug reports, browsing logs and pull requests are welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) and the issues marked
[good first issue](https://github.com/akhilsrinivasp/ebbtide/labels/good%20first%20issue).

## License

MIT
