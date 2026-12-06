# Work on a Mesh project

`meshc guide` shows the active compiler version and the digest of its guide.
Use `meshc update` or `meshpkg update` to refresh an installed toolchain through
the canonical installer; see the [install and update guide](https://meshlang.dev/docs/tooling/#update-an-installed-toolchain).
The [environment-variable reference](https://meshlang.dev/docs/environment-variables/)
covers compiler, runtime, registry, and checker settings.
Run `meshc skills setup --yes --target <agent>` to install the skill for
a coding tool in the current project without prompts (`meshc skills setup --help`
lists targets), or `meshc skills refresh` to update unmodified account-level copies.

## Build, run, and diagnose

For a new app, run `meshc init my_app`, then `cd my_app`. Pass `--clustered`
for a clustered starter or `--template todo-api --db sqlite|postgres` for an
HTTP and database starter. Edit `main.mpl` and run the compiled executable.

```sh
meshc build . --output my_app
./my_app
meshc fmt --check .
meshc lint .
```

`meshc build` compiles a project directory or a standalone `.mpl` file. Build
flags include `--opt-level <level>` (`0` debug, `1` less, `2` release; default
`0`), `--emit-llvm`, `--target <triple>`, and `--plaintext-report <path>`. Run
`meshc plaintext-report [dir] [--output PATH] [--check PATH]` to list every
`declassify` and `@display` export as JSON, and
`meshc migrate [dir] [up|down|status|generate <name>]` for PostgreSQL
migrations. `meshc fmt` accepts `--line-width` and `--indent-size`.

`mesh.toml` supports `[package]` (`entrypoint` selects a non-default entry file),
`[dependencies]`, `[verify]` (`law_roots`), `[native]` (`abi = 1`, `bindings`,
`[[native.libraries]]`), and `[cluster]`. A dependency-free executable can build
without a manifest. Add a manifest for package metadata, dependencies, and
project test discovery.

Run `meshc check [path]` to parse and type-check without building, or add
`--tests` to include test files. Both `meshc` and `meshpkg` accept `--no-color`
and `--json`. With `--json`, compiler diagnostics arrive as one JSON v2 object
per line on stderr. Use the primary location and the `fix` field to repair the
problem. Run `meshc explain` to list the catalog, `meshc explain <CODE|name>`
for one entry (by code or kebab-case name), or `meshc explain --json` for the
catalog on stdout. See [Mesh diagnostics](diagnostics.md) for the stream fields.
For editor integration use `meshc lsp`, and for small interactive checks use
`meshc repl`. Use a build or test when behavior depends on a project, linking,
or the native runtime. [Getting started](https://meshlang.dev/docs/getting-started/) · [Developer tools](https://meshlang.dev/docs/tooling/)

## Split code into modules

`policy/retry_rules.mpl` becomes `Policy.RetryRules`. Write
`from Policy.RetryRules import retry` for an unqualified call, or
`import Policy.RetryRules` and call `RetryRules.retry(...)`. Whole-module
imports collide when two modules share the last segment (such as `A.Utils` and
`B.Utils`), so use selective `from ... import ...` there. Circular and
self-imports are rejected. Both import forms also expose a module's public
structs, sum types and their variants, and type aliases unqualified, even
when they are not named in a selective import. Declare a function `pub` to
make it importable or callable from another module. A selective import of a
private function reports E0035. A qualified call to a private function reports
E0074. Built-in modules such as `List` need no import. Neither do public interfaces
in other project modules. If an implicit interface dependency would form a
cycle, Mesh skips it; an `impl` whose interface is then unavailable reports
[E0071](diagnostics.md#e0071). Move the interface to a module that does not
depend on the implementing module, or remove the reverse dependency.

The root `main.mpl` is unnamed for ordinary source imports. Both `import Main`
and `from Main import name` are errors (`E0031`) when they target that entry
file. Move shared declarations into a named module and import it instead.
Named paths such as `lib/main.mpl` (`Lib.Main`) remain importable.

Project discovery rejects visible symlinks, skips hidden directories and
top-level `tests/`, and stops at nested `mesh.toml` directories. `module Name do ... end`
defines a file-local module, and `pub module` allows imports from other files.
Use a name distinct from file modules. Parenthesize a selective import list to
span multiple lines. See [source and module rules](https://meshlang.dev/docs/reference/#source-files-and-modules)
for qualified types, constructors, patterns, and `impl` headers.

## Resolve dependencies and publish packages

Read the exact dependencies in `mesh.toml` and preserve `mesh.lock`.
Use `meshpkg install` for declared registry dependencies (`--registry` selects
a custom registry) and `meshc deps` for git and path dependencies. The build
uses the resolved sources on disk. Registry dependencies use exact versions. A
named `meshpkg install` downloads the current release and records it in the
lockfile. Add its exact version to the manifest to retain it on a later
manifest install. Use `meshpkg login [--token]`, `meshpkg search <query>`, and
`meshpkg publish` to authenticate, discover, and publish packages.

Import package modules by the package's source-path module name. For
package exports, checksums, publishing, and official packages such as
`mesh-borsh`, `mesh-anchor`, and `mesh-solana`, use the
[package guide](https://meshlang.dev/docs/packages/).

## Choose a native interop boundary

- To call a packaged native archive, use a manifest-listed, bodyless
  `@native("c_symbol")` declaration with a concrete, fully annotated `pub fn`.
  `@native` rejects generic parameters, `where` clauses, guards, invalid C
  identifiers, and nested `Option`/`Result` payloads. Native dependencies
  require checksummed entries in `mesh.lock`. ABI 1 supports `Int`, `Float`,
  `Bool`, `String`, `Bytes`, `U64`, `U128`, and `I128`, plus single-layer
  `Option` and `Result` returns carrying them. Follow the
  [native packages guide](https://meshlang.dev/docs/native-packages/)
  for manifests, layout, target selection, and ownership.
- To call Mesh from a host, use `meshc build . --artifact staticlib` or
  `--artifact cdylib` and `@export("c_symbol")` on the public Mesh function.
  Library builds require at least one `@export` function, reject `main`, C
  keywords, and `mesh_library_*` symbol names, and emit `.h`, `.swift`, `.kt`,
  `.jni.c`, `.ts`, and `.abi.json` binding files alongside the artifact.
  Ordinary exports take `Bytes` and return `Result<Bytes, String>`
  (`Bytes!String`); paired with `@display`, either or both `Bytes` positions
  may be `Plaintext<Bytes>` (still returning `Result<..., String>`). The
  [library builds guide](https://meshlang.dev/docs/library-builds/)
  covers generated headers, lifecycle, host callbacks, and the `@display` boundary.

For tests see [testing](testing.md) (`meshc guide testing`). For pure policy
laws and proof-bearing code see [verification](verification.md)
(`meshc guide verification`). Run `meshc proof` commands from a Mesh source
checkout for [distributed proof scenarios](https://meshlang.dev/docs/distributed-proof/).
