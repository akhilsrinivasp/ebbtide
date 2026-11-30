# Building a byte-identical copy

For Ubuntu 24.04 (ARM64 or x86-64) or macOS. All tools are open source.

```sh
# Ubuntu only
sudo apt-get install -y build-essential curl

# Rust; the exact version comes from rust-toolchain.toml
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none
. "$HOME/.cargo/env"

# In this folder
rustup toolchain install 1.87.0 --profile minimal -t wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.106 --locked
./scripts/build.sh
```

The result is `dist/extension`. Only `pkg/` is generated: Rust (`crates/core`,
`crates/wasm`) compiled to WebAssembly. Other files are copied from `extension/`.
