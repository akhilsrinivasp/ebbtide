# Contributing

Thanks for helping. Ebbtide is small on purpose, so the bar is: does it unload
the right tabs at the right time, without surprising anyone or leaking anything.

## Where to start

- **Bugs**: open an issue with your Firefox version, OS and what happened. If a
  tab unloaded when it shouldn't have (or didn't when it should), say which
  protections and settings were on.
- **Real browsing logs** help more than anything. The unloading policy has only
  been checked in simulation so far. Turn on the browsing log in settings, use
  Firefox normally for a few days, export it, and attach it to an issue. It holds
  times, tab numbers and hashed site codes, never addresses or titles; read the
  file first if you want to be sure.
- **Known gaps**: the README's "Limits" section lists what this release doesn't
  do yet. Each is a reasonable first project; comment on or open an issue first so
  work isn't duplicated.
- **Ideas**: open an issue before a large change, especially one that adds a
  permission, a setting or a dependency.

## Layout

- `crates/core`: the policy engine, in Rust. No clock and no I/O: everything
  arrives as events and a snapshot of the tabs, so it is fully unit-tested.
  - `engine.rs` grades tabs and plans what to unload.
  - `market.rs` prices memory from signs of strain and learns return habits.
  - `protect.rs`, `rules.rs`, `level.rs`, `settings.rs`: what the names say.
  - `examples/tidesim.rs` compares policies on synthetic or logged browsing.
- `crates/wasm`: the JSON binding the extension calls.
- `extension`: the background page, popup, settings page and content script
  (`probe.js`). Plain JavaScript modules, no bundler.
- `tests/e2e`: drives a real, throwaway Firefox with Selenium.

## Build and test

Needs Rust 1.87+ (pinned by `rust-toolchain.toml`) with the
`wasm32-unknown-unknown` target, Node 20+, and Firefox.

```sh
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh                     # output in dist/extension
cargo test --workspace                 # engine and policy tests
cd tests/e2e && npm ci && npm test     # real Firefox, about 10 minutes
cargo run --release -p ebbtide-core --example tidesim   # policy comparison
```

Load `dist/extension/manifest.json` from `about:debugging#/runtime/this-firefox`
to try a build.

Before opening a pull request, run what CI runs:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
./scripts/build.sh && npx --yes addons-linter@latest dist/extension
```

## Ground rules

- **Nothing leaves the computer.** No network requests, telemetry or remote
  code. The content security policy enforces most of this; don't loosen it.
- **Ask for as little as possible.** New permissions should be optional and
  explained in the settings page and in `amo/*.json` approval notes.
- **Never record what people type or read.** `probe.js` notes which fields
  were typed in and how slowly a page responds; keep it to that kind of data.
  Private windows are never logged.
- **Policy changes come with evidence.** A test in `crates/core/tests`, and for
  anything that changes when tabs unload, a `tidesim` comparison before and
  after (paired, over the default 30 traces) in the pull request.
- **Builds must stay reproducible.** Mozilla's reviewers rebuild the WebAssembly
  and compare hashes (see `BUILD.md`), so don't add build-time randomness or
  machine-specific paths, and keep `Cargo.lock` committed.

## Style

`cargo fmt` for Rust. For JavaScript, match the surrounding code: modules,
`const`, early returns, short comments that say why. User-facing text is plain
and short; say what happens, not how clever it is.

By contributing you agree your work is released under the MIT license.
