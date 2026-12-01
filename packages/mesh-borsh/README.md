# mesh-borsh

Bounded Borsh readers and writers for Mesh native packages.

The package is source-only so it never checks in host-specific binaries. Build
the archive for the current host, calculate its SHA-256, then create
`mesh.toml` with that exact target and checksum:

```sh
rustc --crate-name mesh_borsh_native --crate-type staticlib --edition 2021 -O \
  native/lib.rs -o native/libmesh_borsh.a
rustc -vV
shasum -a 256 native/libmesh_borsh.a
```

```toml
[package]
name = "mesh-borsh"
version = "0.1.0"

[native]
abi = 1
bindings = ["bindings/borsh.mpl"]

[[native.libraries]]
target = "<host triple from rustc -vV>"
path = "native/libmesh_borsh.a"
sha256 = "<archive SHA-256>"
```

Use `sha256sum native/libmesh_borsh.a` if `shasum` is unavailable.

Readers copy their input, enforce a caller-selected collection limit, and reject
EOF, invalid booleans, and invalid UTF-8. Writers enforce a caller-selected output
limit. The input and output hard limit is 64 MiB. Call `finish_reader` to reject
trailing data and release the reader, and `finish_writer` to return the bytes and
release the writer. Use the idempotent `close_reader` or `close_writer` when
abandoning a handle early.
