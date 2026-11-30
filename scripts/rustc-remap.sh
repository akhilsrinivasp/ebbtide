#!/usr/bin/env bash
# rustc wrapper: hides this machine's paths. Passing these through RUSTFLAGS
# would mix them into symbol hashes and make the output depend on the folder.
set -euo pipefail
rustc=$1
shift
exec "$rustc" "$@" \
  --remap-path-prefix="${CARGO_HOME:-$HOME/.cargo}=/cargo" \
  --remap-path-prefix="$EBBTIDE_ROOT=/src"
