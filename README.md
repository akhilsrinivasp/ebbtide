# Ebbtide

A Firefox extension that unloads the tabs you've stopped using. When Firefox
starts to struggle it unloads sooner, starting with the tabs you're least likely
to come back to.

- Grades each tab by how you use it (revisits, time spent reading, sessions, tab
  groups, the tab on screen)
- Detects strain from lag instead of memory, since Firefox gives extensions no
  memory API
- No helper program and no memory thresholds to tune
- Never touches tabs playing sound, on a call, holding unsaved input, or on sites
  you keep
- Nothing leaves your computer
- Rust engine compiled to WebAssembly, with a thin JavaScript layer for Firefox

Unloaded tabs stay in the tab strip and reload when you click them.

> **Status** 0.2.1, work in progress. Lag-based unloading is new in this release
> and has only been tested on simulated browsing.
> [Real browsing logs](https://github.com/akhilsrinivasp/ebbtide/issues/1) help
> the most.

## Contents

- [Levels](#levels)
- [The allowance](#the-allowance)
- [When Firefox struggles](#when-firefox-struggles)
- [Unloading by hand](#unloading-by-hand)
- [Protection](#protection)
- [Privacy and permissions](#privacy-and-permissions)
- [Build and run](#build-and-run)
- [Limits](#limits)

## Levels

Each background tab has an idle-time *allowance*. The share used sets its level.

| Level | Allowance used | Notes |
|---|---|---|
| Active | – | On screen, including both halves of a split view |
| Warm | under 25%, or idle less than the minimum | Minimum is 10 minutes by default |
| Cool | 25–60% | |
| Cold | 60–100% | |
| Stale | 100% | Unloaded by the timer |
| Unloaded | – | |

## The allowance

**Base time**

| Mode | Base allowance |
|---|---|
| Gentle | 6 hours |
| Balanced | 4 hours |
| Maximum | 2 hours |
| Custom | Your choice |

The presets match Chrome's Memory Saver. Time away from the computer or asleep
counts at ¼, so a lunch break doesn't empty your window.

**Multipliers**

| Factor | Multiplier |
|---|---|
| Used in the current session | 1.5× |
| Used in the previous session | 1× |
| Each older session | ×0.6 per session |
| Revisits | up to 2× |
| Time spent viewing | up to 1.5× |
| Working set (same tab group as the tab on screen, or opened from it) | 2× |
| Never viewed | 0.75× |
| In a collapsed group | 0.5× |
| Combined | clamped to 0.25×–4× |

- A session ends after 30 minutes without browsing.
- Selecting a tab for under 2 seconds doesn't count as using it.
- An optional cap limits how many tabs stay loaded. The coldest go first.

## When Firefox struggles

Firefox doesn't expose memory use to extensions, so Ebbtide watches for symptoms.

| Signal | How it's measured | Where |
|---|---|---|
| Lag on the page on screen | Late timers, and input delay from Event Timing | Needs page access |
| Firefox unloading tabs itself | Any unload Ebbtide didn't request | Windows and macOS |

**Price.** The signals drive a shadow price on keeping tabs loaded (Kelly's
network pricing).

- Lag above target raises the price multiplicatively, and lag below lowers it.
- With no signal, the price decays slowly.
- The lag target is 80 ms with Firefox's own unloader as backstop (Windows,
  macOS) and 30 ms without it (Linux).

**Bids.** Each tab bids to stay loaded.

```
bid = P(return within the hour) × reload time × (2 if in the working set)
```

- P comes from a Bayesian (Dirichlet process) model of the gaps between your
  past visits to that tab.
- Reload time is measured per site.
- Tabs bidding below the price unload early, lowest bid first (GreedyDual-Size).

**Guarantees**

- The minimum idle time and every protection still apply.
- No per-machine tuning. In simulation the same settings held up on the 6 GB and
  24 GB machines modelled.
- Can be turned off in settings.

## Unloading by hand

The popup unloads by depth, across all windows, one window or one session.

| Depth | Unloads | Shortcut |
|---|---|---|
| Skim | Stale | |
| Ebb | Cold and stale | |
| Low tide | Cool and colder | Alt+Shift+E |
| Drain | Every unprotected background tab | |
| Seabed | Also pinned tabs, PDFs and paused media | |

- Alt+Shift+U unloads the current tab.
- The tab context menu has more options.
- The popup can reload the last batch it unloaded.

## Protection

| Never unloaded | Only by Seabed or by hand |
|---|---|
| On screen | Pinned |
| Playing sound | Just stopped playing |
| Using camera, microphone or screen | Media paused partway |
| In a private window | PDFs |
| Tabs and sites you keep | Asking for attention |
| Unsaved input | Still loading |
| Would ask before leaving | |

Firefox's `tabs.discard()` reports success even when it declines. Ebbtide checks
every tab afterwards and backs off from ones that refused, starting at 30
minutes.

## Privacy and permissions

No telemetry and no network access. Nothing leaves your computer.

| Permission | Required | Used for |
|---|---|---|
| tabs, tab groups, menus, storage, alarms, idle state, scripting | Yes | Core features |
| Access to all sites | No | Unsaved input, paused media, lag on slow pages |

The page script records *which* fields you typed in, never what you typed, and
how long the page takes to respond, never what you did there.

**Browsing log** (off by default)

- Records opening, switching, closing and unloading tabs, time away, and reload
  times, for testing unloading policies on real browsing.
- Sites are stored as codes, a hash of the host name with a random secret that
  stays in the browser.
- No addresses, titles, page content or private windows.
- Stays in Firefox until you export it. Deleting it deletes the secret too.

## Build and run

Needs Rust 1.87+ with the `wasm32-unknown-unknown` target.

```sh
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh
```

1. Open `about:debugging#/runtime/this-firefox`.
2. Choose **Load Temporary Add-on** and pick `dist/extension/manifest.json`.

Temporary add-ons are removed when Firefox restarts. To keep it, sign it at
[addons.mozilla.org](https://addons.mozilla.org/developers/) (unlisted works),
or use Developer Edition with `xpinstall.signatures.required` off.

| Doc | Covers |
|---|---|
| [CONTRIBUTING.md](CONTRIBUTING.md) | Tests, the policy simulator, code layout |
| [BUILD.md](BUILD.md) | Reproducible build for Mozilla's reviewers |
| `scripts/sign.sh listed\|unlisted` | Submits to Mozilla |

## Limits

- Unloading is the only action Firefox allows on a tab. There's no freezing, so
  levels decide *which* tabs unload, not how deeply.
- Muted Picture-in-Picture and receive-only WebRTC without sound are invisible to
  extensions. Keep those tabs or add a site rule.
- Some Firefox versions don't dim icons of tabs unloaded by extensions (bug
  2000401).
- Keeping a single tab lasts until Firefox restarts. Site rules are permanent.
- Known gaps in lag-based unloading are tracked as
  [open issues](https://github.com/akhilsrinivasp/ebbtide/issues).

## Sources

| Source | Used for |
|---|---|
| Chromium [`memory_saver_mode_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc) | Timings, revisit caps |
| Chromium [`discard_eligibility_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) | Protections |
| Firefox [`TabUnloader.sys.mjs`](https://searchfox.org/firefox-main/source/browser/components/tabbrowser/TabUnloader.sys.mjs) and [docs](https://firefox-source-docs.mozilla.org/browser/tabunloader/) | 10-minute minimum, never-unload list |
| Kelly, Maulloo and Tan, "Rate control for communication networks: shadow prices, proportional fairness and stability" (1998) | The price |
| Cao and Irani, "Cost-aware WWW proxy caching algorithms" (1997) | Unloading order |

The Chromium and Firefox behaviour was reimplemented from how it behaves. No code
was copied.

## Contributing

Bug reports, browsing logs and pull requests are welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) and the
[good first issues](https://github.com/akhilsrinivasp/ebbtide/labels/good%20first%20issue).

## License

MIT
