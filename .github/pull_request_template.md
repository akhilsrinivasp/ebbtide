## What and why

<!-- What changes for someone using Ebbtide, and why. Link the issue. -->

## Checks

- [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass
- [ ] Built with `./scripts/build.sh`, and tried in Firefox (or ran `tests/e2e`)
- [ ] No new network access, and any new permission is optional and explained
- [ ] For changes to when tabs unload: a `tidesim` comparison before and after

<!-- See CONTRIBUTING.md. -->
