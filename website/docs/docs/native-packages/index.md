---
title: Native Packages
description: Call checksummed static native libraries from Mesh through the manifest-gated ABI 1 boundary.
---

# Native Packages

Use native packages for code impractical to write in Mesh, such as
cryptography, binary codecs, or vendor SDK bindings. They combine ordinary
Mesh modules with manifest-declared bindings, a checksummed static library
per supported target, and typed public `@native` declarations for C ABI symbols.

`meshc` verifies the selected archive before every link and never runs package
build scripts. Build the archives before publishing. Native code can crash the
process or violate memory safety, so document its ownership contract.

## Complete minimal package

In `mesh.toml`, opt into ABI 1 and list the binding files:

```toml
[package]
name = "native-math"
version = "0.1.0"

[native]
abi = 1
bindings = ["bindings/math.mpl"]

[[native.libraries]]
target = "aarch64-apple-darwin"
path = "native/aarch64-apple-darwin/libmath.a"
sha256 = "64-lowercase-hex-characters"
```

In `bindings/math.mpl`, declare the foreign function without a body:

```mesh
@native("mesh_math_add")
pub fn add(left :: Int, right :: Int) -> Int
```

Import the function in `main.mpl`:

```mesh
from Bindings.Math import add

fn main() do
  add(20, 22) |> String.from() |> println()
end
```

Build the archive from `native/math.c` at the declared path. See the
[native-math example](https://github.com/hyperpush-org/mesh-lang/tree/main/examples/native-math)
for the complete C and Mesh files. Replace the placeholder checksum with
the output of `shasum` before running `meshc build`:

```bash
mkdir -p native/aarch64-apple-darwin
cc -c native/math.c -o native/math.o
ar rcs native/aarch64-apple-darwin/libmath.a native/math.o
shasum -a 256 native/aarch64-apple-darwin/libmath.a

meshc build .
./output
```

Use the exact target reported by your Rust toolchain:

```bash
rustc -vV | sed -n 's/^host: //p'
```

Use `sha256sum` instead of `shasum -a 256` if that is your system's SHA-256 tool.

## Manifest rules

### `abi`

The manifest accepts only `abi = 1`.

### `bindings`

Each binding path must be relative to the package root, end in `.mpl`, and
resolve inside the package. The compiler rejects `@native` in modules not
explicitly listed in `bindings`. Normal imports and visibility rules apply.

### `libraries`

Each `[[native.libraries]]` entry describes one prebuilt library:

| Field | Contract |
| --- | --- |
| `target` | Exact target triple used by `meshc build --target`; no wildcard or fallback matching |
| `path` | Package-relative `.a` file, or `.lib` for a `windows-msvc` target |
| `sha256` | Lowercase, 64-character SHA-256 digest of the archive |

Declare one archive per exact target. The build fails if the target is
missing, the path escapes the package root, or the digest differs.

For example:

```toml
[[native.libraries]]
target = "x86_64-unknown-linux-gnu"
path = "native/x86_64-unknown-linux-gnu/libcodec.a"
sha256 = "..."

[[native.libraries]]
target = "aarch64-apple-darwin"
path = "native/aarch64-apple-darwin/libcodec.a"
sha256 = "..."

[[native.libraries]]
target = "x86_64-pc-windows-msvc"
path = "native/x86_64-pc-windows-msvc/codec.lib"
sha256 = "..."
```

ABI 1 accepts only package-owned static archives, not linker flags,
system-library names, or build commands.

## Declaration rules

A native declaration has this shape:

```mesh
@native("vendor_symbol")
pub fn operation(input :: Bytes, limit :: Int) -> Bytes!String
```

Every declaration must be `pub`, bodyless, and name one non-empty C identifier.
Annotate every parameter and the return type. Generics, `where` clauses, and
function guards are not allowed.

Only the following value types cross ABI 1:

| Mesh type | C ABI representation |
| --- | --- |
| `Int` | `int64_t` |
| `Float` | `double` |
| `Bool` | `uint8_t`, where `0` is false and `1` is true |
| `String` | Opaque pointer |
| `Bytes` | Opaque pointer |
| `U64` | Opaque pointer |
| `U128` | Opaque pointer |
| `I128` | Opaque pointer |

Parameters must use these types. Returns may also use `Option<T>` or
`Result<T, E>` with payloads of these types. ABI 1 rejects user structs,
tuples, collections, closures, actors, interfaces, traits, and generic values.
Encode richer data as bounded `Bytes` or `String`.

## Tagged returns

`Option` and `Result` returns use a tagged pair:

| Return | Tag |
| --- | --- |
| `Some(value)` | `0` |
| `None` | `1` |
| `Ok(value)` | `0` |
| `Err(error)` | `1` |

The C ABI shape is `{ uint8_t tag; void *value; }`. Follow the allocation
rules below for scalar payloads and error strings.

## Ownership and failure rules

- Pointer parameters are borrowed for the duration of the call. Do not retain
  or free them.
- Pointer returns become Mesh-owned. Allocate them with a Mesh runtime
  constructor or `mesh_gc_alloc_actor`.
- Create returned error strings with `mesh_string_new`, never borrowed C strings.
- Box scalar `Option` and `Result` payloads with `mesh_gc_alloc_actor`.
- Represent a native-owned resource as an `Int` handle and provide an explicit,
  idempotent close operation. Never serialize or reinterpret a handle as a
  pointer.
- Report recoverable failures with `Result`. Never panic, unwind, or long-jump
  across the ABI.

A native crash, invalid pointer, buffer overrun, or ownership violation can
fail the process. The runtime cannot convert these failures to `Err`.

## Resolving a native dependency

Follow the [package install and lock workflow](/docs/packages/#install-and-lock)
before building. Path dependencies resolve from their declared local paths.
The compiler walks transitive dependencies, loads declared binding modules,
verifies the selected archive's SHA-256 for the effective target, and links it
into the binary.

```bash
meshc deps
meshpkg install
meshc build . --target x86_64-unknown-linux-gnu
```

For mixed sources, run the commands in the order shown. Cross-compilation
requires the target's linker and system toolchain. Adding a Rust target alone
does not supply C linkers or system libraries.

## Publishing

`meshpkg publish` includes every declared binding and native library. It
verifies every declared native digest before upload.

Before publishing:

1. Build every target archive you intend to support.
2. Compute and record every SHA-256.
3. Test each target independently.
4. Confirm that unsupported targets fail with a clear missing-target error.
5. Publish a new immutable package version whenever an archive changes.

Registry package names are owner-scoped. See [Packages and the Registry](/docs/packages/)
for authentication, exact versions, lockfiles, and publishing rules.

## Security checklist

- Keep the ABI small and concrete.
- Bound all input lengths and output allocation.
- Validate enum tags, UTF-8, numeric conversions, and trailing bytes.
- Make handle close operations safe to call during error cleanup.
- Never retain a borrowed Mesh pointer.
- Do not depend on secrets passed through package build scripts. Mesh never runs them.
- Treat archive checksums as integrity checks, not a review of native code.
