#!/usr/bin/env bash
# rustc wrapper that makes the WebAssembly the same wherever it is built.
#
# - Hides this machine's paths. Passing these through RUSTFLAGS would mix them
#   into symbol hashes.
# - Replaces Cargo's crate metadata, which depends on the build machine's
#   platform and decides symbol names and so the order of functions, with the
#   package's name and version.
set -euo pipefail
rustc=$1
shift

args=()
wasm=no
for arg in "$@"; do
  [[ "$arg" == wasm32-unknown-unknown ]] && wasm=yes
  args+=("$arg")
done
if [[ $wasm == yes ]]; then
  for i in "${!args[@]}"; do
    if [[ "${args[i]}" == metadata=* ]]; then
      args[i]="metadata=${CARGO_PKG_NAME:-}-${CARGO_PKG_VERSION:-}"
    fi
  done
fi
exec "$rustc" "${args[@]}" \
  --remap-path-prefix="${CARGO_HOME:-$HOME/.cargo}=/cargo" \
  --remap-path-prefix="$EBBTIDE_ROOT=/src"
