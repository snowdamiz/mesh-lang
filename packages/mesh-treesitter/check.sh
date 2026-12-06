#!/bin/sh
set -eu
export LC_ALL=C
package=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
meshc=${MESHC:-meshc}

# No mock runtime: the generated native library is linked into both Mesh
# test code and an ordinary Mesh executable using this compiler/runtime.
"$meshc" --version
cargo test --locked --manifest-path "$package/Cargo.toml" --lib
sh "$package/build-native.sh"
"$meshc" test "$package/tests"

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
"$meshc" build "$package/smoke" --output "$scratch/fixture-reader"
python3 "$package/scripts/verify-fixtures.py" "$scratch/fixture-reader" \
    "${TREE_FIXTURE_RECEIPTS:-$scratch/facts}"
