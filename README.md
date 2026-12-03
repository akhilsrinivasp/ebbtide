# Ebbtide

Ebbtide is a Firefox extension that unloads the tabs you've stopped using. It
grades each tab by how you actually use it (revisits, time spent reading,
sessions, tab groups and the tab on screen all count), and when Firefox starts
to struggle it unloads earlier, beginning with the tabs you're least likely to
come back to.
Unloaded tabs stay in the tab strip and reload when you click them.

Firefox doesn't let extensions see memory use, so Ebbtide doesn't try to. It
watches for lag instead and learns how often you return to each tab. That means
there's no helper program to install and no memory thresholds to tune.

Tabs that are playing sound, on a call, holding unsaved input, or on sites you
keep are never touched. Nothing leaves your computer.

The engine is written in Rust and compiled to WebAssembly, with a thin
JavaScript layer that talks to Firefox.

> Version 0.2.1 is a work in progress. The lag-based unloading is new in this
> release and so far has only been tested on simulated browsing.
> [Real browsing logs](https://github.com/akhilsrinivasp/ebbtide/issues/1) are
> the most useful thing you can contribute.

## How it works

### Levels

Each background tab gets an *allowance* of idle time, and the share of it the
tab has used up sets its level.

| Level | Allowance used | |
|---|---|---|
| Active | – | On screen, including both halves of a split view |
| Warm | under 25%, or idle less than the minimum (10 minutes by default) | |
| Cool | 25–60% | |
| Cold | 60–100% | |
| Stale | 100% | Unloaded by the timer |
| Unloaded | – | |

### The allowance

Gentle, Balanced and Maximum start from 6, 4 and 2 hours, the same as Chrome's
Memory Saver. Custom uses whatever you set. Time away from the computer or
asleep counts at a quarter, so a lunch break doesn't empty your window.

Thirty minutes without browsing starts a new session. Tabs used in the current
session get 1.5× the allowance, tabs from the previous session get 1×, and each
older session multiplies it by 0.6.

The allowance then stretches or shrinks with how you use the tab.

- Revisits stretch it up to 2×, and time spent viewing up to 1.5×.
- Tabs in the *working set* (the same tab group as the tab on screen, or opened
  from it) get 2×.
- Tabs you never looked at get 0.75×, and tabs in collapsed groups 0.5×.
- The combined multiplier is clamped between 0.25× and 4×.
- Selecting a tab for less than two seconds doesn't count as using it.

You can also cap how many tabs stay loaded, in which case the coldest go first.

### When Firefox struggles

Since extensions can't read memory use, Ebbtide looks for two symptoms of
memory running short.

1. The page on screen responds slowly. Ebbtide measures how late timers fire and
   how long clicks and key presses wait before the page handles them (Event
   Timing). This needs access to pages.
2. Firefox unloads tabs itself because memory ran out. Firefox does this on
   Windows and macOS, and any unload Ebbtide didn't ask for is taken as a sign.

These drive a *shadow price* on keeping tabs loaded, in the sense of Kelly's
network pricing. Lag above the target pushes the price up multiplicatively, lag
below it brings the price down, and with no signal it decays slowly. The target
is 80 ms where Firefox's own unloader is there as a backstop (Windows, macOS)
and 30 ms where it isn't (Linux).

Each tab bids to stay loaded with

    bid = P(you return within the hour) × reload time × 2 if in the working set

P comes from a Bayesian (Dirichlet process) model of the gaps between your past
visits to that tab, and reload time is measured per site. Tabs whose bid falls
below the price unload early, lowest bid first, which is the GreedyDual-Size
rule from web caching.

Because the price is driven by how Firefox responds rather than by fixed memory
thresholds, the same settings work on any machine. In simulation they held up on
both the 6 GB and 24 GB machines the simulator models. The minimum idle time and
every protection still apply, and you can turn this off in settings.

## Using it

The popup unloads by depth, across all windows, one window or one session.

1. **Skim** unloads stale tabs.
2. **Ebb** unloads cold and stale tabs.
3. **Low tide** unloads cool tabs and colder (Alt+Shift+E).
4. **Drain** unloads every unprotected background tab.
5. **Seabed** also takes pinned tabs, PDFs and paused media.

Alt+Shift+U unloads the current tab, and the tab context menu has more options.
The popup can reload the last batch it unloaded.

## What's protected

Ebbtide never unloads tabs that are on screen, playing sound, using the camera,
microphone or screen, or in private windows. It also leaves alone tabs and sites
you've chosen to keep, tabs with unsaved input, and pages that would ask before
leaving.

Pinned tabs, tabs that just stopped playing, media paused partway, PDFs, tabs
asking for attention and tabs still loading are only unloaded by Seabed or by
hand.

Firefox's `tabs.discard()` reports success even when it declines, so Ebbtide
checks every tab afterwards and backs off from ones that refused, starting at
30 minutes.

## Privacy and permissions

Nothing leaves your computer. There is no telemetry and no network access.

The required permissions are tabs, tab groups, menus, storage, alarms, idle state
and scripting.

Access to all sites is optional. With it, Ebbtide can find unsaved input and
paused media and notice slow pages. A small script records *which* fields you
typed in but never what you typed, and how long the page on screen takes to
respond but never what you did there.

Settings also has a browsing log, off unless you turn it on. It records when you
open, switch to, close and unload tabs, when you're away, and how long reloads
take, so unloading policies can be tested on real browsing. Sites are stored as
codes, a hash of the host name with a random secret that never leaves the
browser. It stores no addresses, titles or page content, and nothing from
private windows. The log stays in Firefox until you export it, and deleting it
deletes the secret too.

## Build and run

You'll need Rust 1.87 or later with the `wasm32-unknown-unknown` target.

```sh
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh
```

Then open `about:debugging#/runtime/this-firefox`, choose **Load Temporary
Add-on** and pick `dist/extension/manifest.json`. Temporary add-ons are removed
when Firefox restarts. To keep it installed, sign it at
[addons.mozilla.org](https://addons.mozilla.org/developers/) (unlisted is fine)
or use Developer Edition with `xpinstall.signatures.required` turned off.

Testing, the policy simulator and the code layout are covered in
[CONTRIBUTING.md](CONTRIBUTING.md). The build steps for Mozilla's reviewers are
in [BUILD.md](BUILD.md), and `scripts/sign.sh listed|unlisted` submits a build.

## Limits

- Unloading is the only thing Firefox lets extensions do to a tab. There's no
  way to freeze one, so levels decide *which* tabs unload, not how deeply.
- Extensions can't see muted Picture-in-Picture or receive-only WebRTC without
  sound. Keep those tabs or add a site rule for them.
- Some Firefox versions don't dim the icons of tabs unloaded by extensions
  (bug 2000401).
- Keeping a single tab lasts until Firefox restarts. Site rules are permanent.

Known gaps in the lag-based unloading, and ideas for fixing them, are tracked as
[open issues](https://github.com/akhilsrinivasp/ebbtide/issues).

## Sources

- Chromium's [`memory_saver_mode_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/memory_saver_mode_policy.cc) (timings, revisit caps) and [`discard_eligibility_policy.cc`](https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) (protections)
- Firefox's [`TabUnloader.sys.mjs`](https://searchfox.org/firefox-main/source/browser/components/tabbrowser/TabUnloader.sys.mjs) (10-minute minimum, never-unload list) and its [documentation](https://firefox-source-docs.mozilla.org/browser/tabunloader/)
- Kelly, Maulloo and Tan, "Rate control for communication networks: shadow prices, proportional fairness and stability" (1998), for the price
- Cao and Irani, "Cost-aware WWW proxy caching algorithms" (1997), for the unloading order

The Chromium and Firefox behaviour was reimplemented from how it behaves, and no
code was copied.

## Contributing

Bug reports, browsing logs and pull requests are all welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) and the issues marked
[good first issue](https://github.com/akhilsrinivasp/ebbtide/labels/good%20first%20issue).

## License

MIT
