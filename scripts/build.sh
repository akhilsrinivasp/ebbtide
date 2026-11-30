#!/usr/bin/env bash
# Builds the extension into dist/extension. Pass --package for an .xpi-style zip.
set -euo pipefail
cd "$(dirname "$0")/.."

want=$(sed -n 's/^wasm-bindgen = "=\(.*\)"/\1/p' crates/wasm/Cargo.toml)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
if [[ "$have" != "$want" ]]; then
  echo "Need wasm-bindgen-cli $want (found: ${have:-none}):" >&2
  echo "  cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

# Keep this machine's paths out of the binary's panic messages.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=$PWD=/src"
cargo build --release --locked -p ebbtide-wasm --target wasm32-unknown-unknown

rm -rf dist/extension
mkdir -p dist
cp -R extension dist/extension
wasm-bindgen --target web --no-typescript --out-dir dist/extension/pkg \
  target/wasm32-unknown-unknown/release/ebbtide_wasm.wasm
rm -f dist/extension/pkg/.gitignore dist/extension/pkg/package.json
find dist/extension -name .DS_Store -delete

if [[ "${1:-}" == "--package" ]]; then
  version=$(sed -n 's/.*"version": "\(.*\)".*/\1/p' extension/manifest.json)
  out="dist/ebbtide-$version.zip"
  rm -f "$out"
  (cd dist/extension && zip -qr "../../$out" .)
  echo "$out"
fi
ls -l dist/extension/pkg
