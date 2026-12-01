#!/bin/sh
# Build the source-only native archive explicitly; Mesh never runs Cargo.
set -eu
export LC_ALL=C
package=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
if [ "$#" -gt 1 ]; then
    echo "usage: $0 [target-triple]" >&2
    exit 2
fi
rustc_info=$(rustc -vV)
target=${1:-$(printf '%s\n' "$rustc_info" | sed -n 's/^host: //p')}
case "$target" in
    x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu|x86_64-apple-darwin|aarch64-apple-darwin) ;;
    *) echo "unsupported target: $target" >&2; exit 2 ;;
esac
if [ ! -f "$package/Cargo.lock" ]; then
    echo "Generate and review the package Cargo.lock before building --locked." >&2
    exit 2
fi

cd "$package"
# Use the same Rust toolchain as the Mesh compiler/runtime being linked.
cargo build --locked --release --lib --target "$target" --target-dir "$package/target"

# Publish a content-addressed archive before replacing its local manifest.
archive=libmesh_treesitter.a
staging=$(mktemp -d "$package/.archive.XXXXXXXX")
trap 'rm -rf "$staging"' EXIT
trap 'exit 1' HUP INT TERM
cp "$package/target/$target/release/$archive" "$staging/$archive"
if command -v sha256sum >/dev/null 2>&1; then
    sum=$(sha256sum < "$staging/$archive")
else
    sum=$(shasum -a 256 < "$staging/$archive")
fi
sha=${sum%% *}
relative="archives/$target/$sha/$archive"
mkdir -p "$package/archives/$target/$sha"
mv "$staging/$archive" "$package/$relative"
cat > "$staging/mesh.toml" <<MANIFEST
[package]
name = "mesh-treesitter"
version = "0.1.0"

[native]
abi = 1
bindings = ["bindings/treesitter.mpl"]

[[native.libraries]]
target = "$target"
path = "$relative"
sha256 = "$sha"
MANIFEST
mv "$staging/mesh.toml" "$package/mesh.toml"
printf 'Mesh native archive: %s (%s)\n' "$relative" "$target"
