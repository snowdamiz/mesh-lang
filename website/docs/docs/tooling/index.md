---
title: Developer Tools
description: Complete meshc and meshpkg command reference, including builds, dependencies, migrations, formatting, tests, REPL, LSP, editors, and proof commands.
---

# Developer Tools

Mesh ships two CLI tools: the `meshc` compiler and the `meshpkg` registry
client. See [Tool Summary](#tool-summary) for a command index.

## Install the CLI tools

The installers support macOS and GNU libc Linux
(`x86_64` and `arm64`), and Windows `x86_64`.

Run the guided installer to choose options before installing. If the installer
has no usable interactive terminal, it installs with default options.
Use the arrow keys and Enter to install with the defaults or to customize the
release version, PATH configuration, and optional coding-tool setup. The
installer shows its plan before it changes any files.

**macOS and Linux:**

```bash
sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --
```

**Windows x86_64 (PowerShell):**

```powershell
& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))
```

### Install for agents and CI

For coding agents, CI, and other automation, use the explicit agent mode.
It never prompts, requires no arrow keys, and prints plain, line-oriented
status without ANSI escapes. It installs the default toolchain version and
does not set up new Mesh skills automatically.

**macOS and Linux**

```bash
sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install --agent "$@"' --
```

**Windows (PowerShell)**

```powershell
& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1))) -Agent
```

With either guided or agent installation, compiler versions that default to
native verification need neither Z3 nor Lean for ordinary checks of admitted
laws and proofs with `meshc verify` or embedded proofs with `meshc build` and
`meshc test`. These proof checks work offline after installation. Older compiler
versions retain their documented behavior. The external reference backend
remains an explicit, optional choice on native-by-default versions; see
[Laws and Proofs](/docs/laws-and-proofs/).

### Verify the install

Verify both binaries:

```bash
meshc --version
meshpkg --version
```

If you are continuing in the same shell after installation, refresh its
`PATH` or verify the binaries by their absolute paths instead.

**macOS and Linux**

```bash
"$HOME/.mesh/bin/meshc" --version
"$HOME/.mesh/bin/meshpkg" --version
export PATH="$HOME/.mesh/bin:$PATH"
```

**Windows (PowerShell)**

```powershell
& "$env:USERPROFILE\.mesh\bin\meshc.exe" --version
& "$env:USERPROFILE\.mesh\bin\meshpkg.exe" --version
$env:Path = "$env:USERPROFILE\.mesh\bin;$env:Path"
```

When built from a Git checkout, `meshc --version` includes the commit if the
build could verify it. Local edits can differ from that commit. Source archives
and `meshc -V` report only the package version.

The installers put the binaries in `~/.mesh/bin` and the runtime archives
(`libmesh_rt.a` and `libmesh_test_rt.a`, or `mesh_rt.lib` and
`mesh_test_rt.lib` on Windows) in `~/.mesh/lib`. If you move the
installation or extract the archive manually, keep `bin/meshc` and the
archives in `lib/` under the same prefix for `meshc build` and `meshc test`.

`meshc build` links with the system C compiler driver: `cc` on macOS and Linux
(the Xcode Command Line Tools, or `build-essential` and its equivalents), and
`clang` from LLVM 21 on Windows, taken from `LLVM_SYS_211_PREFIX\bin` when that
variable is set and from `PATH` otherwise.

The installers check both archives against `SHA256SUMS`, using the basename
with or without a `./` prefix. A mismatch fails the install. Set
`MESH_INSTALL_STRICT_PROOF=1` to require a valid checksum entry for both.
See [installer environment variables](/docs/environment-variables/#installers-and-updates).

### Update an installed toolchain

To update both binaries through the installer, run either command:

```bash
meshc update
meshpkg update
```

`meshc update --json` hides installer output. On failure, diagnostic
`X0301` includes the last lines of that output.

For a specific version or to uninstall, download the installer:

```bash
curl -sSf https://meshlang.dev/install.sh -o /tmp/mesh-install.sh
sh /tmp/mesh-install.sh --version <version>
sh /tmp/mesh-install.sh --uninstall
```

Use `--agent` for plain, unattended installation or `--yes` to accept
default choices without prompts. Pass `--no-modify-path` to leave existing PATH
configuration unchanged. Use `--help` for options.
Append installer options after the final `--` in either Unix command.
On Windows, invoke the downloaded PowerShell script with `-Version`,
`-Uninstall`, `-Agent`, `-Yes`, `-NoModifyPath`, or `-Help`. Uninstall removes the whole `~/.mesh`
directory (both commands, the runtime libraries, and the `meshpkg` registry
credentials) and the PATH changes managed by the installer.

For contributions and unsupported targets, see the
[source-build prerequisites](/docs/getting-started/#alternative-build-from-source).

## Read the offline guide and install the Mesh skill

Run `meshc guide` to list topics or `meshc guide syntax` for examples such as
the slot pipe. The guide works offline from the compiler executable. Its
SHA-256 identifies its content even when compiler versions match.

Interactive installation offers skill setup for your coding tools. Open the picker at any time,
including from a source-built or manually extracted compiler:

```bash
meshc skills setup
```

Choose hosts and account or project scope, then confirm the destinations.
Project scope uses the nearest enclosing Mesh project or Git repository,
otherwise the current directory. Hosts that use the same directory discover
the same copy.

| Host | Project directory | Account directory |
| --- | --- | --- |
| Codex | `.agents/skills/mesh` | `~/.agents/skills/mesh` |
| Claude Code | `.claude/skills/mesh` | `~/.claude/skills/mesh` |
| Cursor | `.agents/skills/mesh` | `~/.cursor/skills/mesh` |
| Gemini CLI | `.gemini/skills/mesh` | `~/.gemini/skills/mesh` |
| GitHub Copilot CLI | `.github/skills/mesh` | `~/.copilot/skills/mesh` |

On Windows, `~` refers to `%USERPROFILE%`. Your coding tool manages its own
workspace trust and permissions.

Fresh unattended installs (`--agent`, `-Agent`, `--yes`, `-Yes`) leave skill setup optional.
Upgrades refresh only Mesh-installed account copies that match their recorded
digest. Mesh reports paths with local edits, extra files, symlinks, or copies
managed by another tool. Project copies stay pinned until you confirm setup
again at project scope.

For optional unattended project setup, run the following from your project
directory, using the ID of your coding tool (here, Codex):

```bash
meshc skills setup --yes --target codex
```

Repeat `--target` to select multiple hosts. Run `meshc skills setup --help`
for the supported agent IDs.

Run `meshc skills refresh` to refresh account copies without reinstalling Mesh.

## Verify laws and proofs {#verify-a-pure-policy}

`meshc verify` checks pure code against laws and mathematical proofs, distinct
from the [release proof commands](#proof-commands). See [Laws and Proofs](/docs/laws-and-proofs/)
for examples, optional reference checker setup, and verification limits. The
default native backend needs no Z3 or Lean for admitted laws and proofs.

| Command | Purpose |
| --- | --- |
| `meshc verify [dir]` | Verify the project's discovered laws and proofs |
| `meshc verify [dir] --backend reference` | Select the pinned external reference checkers explicitly |
| `meshc verify [dir] --list` | List resolved requirements without running a checker |
| `meshc verify [dir] --json` | Report results and diagnostics in JSON |
| `meshc verify [dir] --preserve <inventory>` | Require preservation and verification of a trusted baseline |
| `meshc verify [dir] --verdict` | Require both native evidence checkers for admitted automatic laws and authored proofs |
| `meshc verify [dir] --emit-proof <dir>` | Export checked proof artifacts |
| `meshc replay <artifact> --verdict` | Independently recheck native evidence; add `--project <dir>` to bind it to current requirements and modeled code |
| `meshc guide verification` | Read the offline verification guide |

For embedded proofs during build/test, set `MESH_VERIFY_BUILD_BACKEND=reference` to select the pinned Lean path. Older compiler versions keep their original defaults.

Verification tutorials:

- <span id="run-the-retry-law"></span>[Run the retry law](/docs/laws-and-proofs/#run-the-retry-law)
- <span id="prove-a-recursive-list-function"></span>[Prove a recursive list function](/docs/laws-and-proofs/#prove-a-recursive-list-function)
- <span id="state-a-theorem-and-reuse-its-proof"></span>[State a theorem and reuse its proof](/docs/laws-and-proofs/#state-a-theorem-and-reuse-its-proof)
- <span id="bind-compiled-types-and-generic-functions"></span>[Bind compiled types and generic functions](/docs/laws-and-proofs/#bind-compiled-types-and-generic-functions)
- <span id="use-proofs-in-a-mesh-program"></span>[Use proofs in a Mesh program](/docs/laws-and-proofs/#use-proofs-in-a-mesh-program)
- <span id="recheck-and-export-proofs"></span>[Recheck and export proofs](/docs/laws-and-proofs/#recheck-and-export-proofs)
- <span id="prove-a-compiled-sort"></span>[Prove a compiled sort](/docs/laws-and-proofs/#prove-a-compiled-sort)
- <span id="choose-which-laws-to-check"></span>[Choose which laws to check](/docs/laws-and-proofs/#choose-which-laws-to-check)
- <span id="read-the-verdict"></span>[Read the verdict](/docs/laws-and-proofs/#read-the-verdict)
- <span id="preserve-requirements-in-ci"></span>[Preserve requirements in CI](/docs/laws-and-proofs/#preserve-requirements-in-ci)

## Create a project

### Creating a New Project

Use `meshc init` to scaffold a new project:

```bash
meshc init my_app
```

This creates the following structure:

```
my_app/
  mesh.toml
  main.mpl
```

The minimal `main.mpl` program:

```mesh
fn main() do
  println("Hello from Mesh!")
end
```

`meshc init` refuses a name whose directory already exists. `--clustered` and
`--template` cannot be combined, `todo-api` is the only template, and
`--db sqlite|postgres` applies only to that template (default `sqlite`).

Generate a minimal clustered app:

```bash
meshc init --clustered my_clustered_app
```

The scaffold uses a package-only `mesh.toml`, `Node.start_from_env()` in
`main.mpl`, and `@cluster pub fn add()` in `work.mpl`. Its README explains
[node bootstrap variables](/docs/environment-variables/#node-bootstrap) and
the runtime CLI, and links to the Todo examples below.
Follow the [Clustered Example](/docs/getting-started/clustered-example/) to run it.

To migrate older code, replace `clustered(work)` with source-declared
`@cluster`, remove the placement stanza, and use ordinary function names
instead of `execute_declared_work(...)` or `Work.execute_declared_work`.
The manifest configures deployment policy, not handler identity.
See [Cluster migration](/docs/cluster-migration/).

Generate a local Todo API:

```bash
meshc init --template todo-api --db sqlite my_local_todo
```

The [SQLite Todo starter](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-sqlite/README.md)
is single-node only, with package tests, local `/health`, actor-backed write
rate limiting, and Docker packaging of `meshc build .`. It has no
`work.mpl`, `HTTP.clustered(...)`, or `meshc cluster` workflow.

For a shared or deployable Todo API, use PostgreSQL:

```bash
meshc init --template todo-api --db postgres my_shared_todo
```

The [PostgreSQL Todo starter](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-postgres/README.md)
declares `@cluster pub fn sync_todos()` in `work.mpl` and boots through
`Node.start_from_env()` in `main.mpl`. It uses `HTTP.clustered(...)` for
`GET /todos`, `GET /todos/:id`, and idempotent `POST /todos`. `GET /health`
and unsafe-keyless `PUT` and `DELETE` stay local. Its Dockerfile packages the
binary from `meshc build .`.

Inspect a running clustered app:

```bash
meshc cluster status <node-name@host:port> --json
meshc cluster continuity <node-name@host:port> --json
meshc cluster continuity <node-name@host:port> <request_key> --json
meshc cluster diagnostics <node-name@host:port> --json
```

List continuity records first to find startup or request keys.
See [Autonomous Clusters](/docs/autonomous-clusters/) for production routing,
continuity, and capacity, or [Distributed Proof](/docs/distributed-proof/) for
the Docker/PostgreSQL release verification.

### Project Manifest

Declare the package and its dependencies in `mesh.toml`:

```toml
[package]
name = "my_app"
version = "0.1.0"

[dependencies]
```

To override the default `main.mpl` entrypoint, set
`[package].entrypoint = "lib/start.mpl"`:

```toml
[package]
name = "my_app"
version = "0.1.0"
entrypoint = "lib/start.mpl"

[dependencies]
```

The entrypoint must be a relative path that stays inside the project and ends
in `.mpl`.

| `[package]` key | Required | Meaning |
|-----------------|----------|---------|
| `name` | yes | Package name; a published package is scoped as `login/name` |
| `version` | yes | Package version |
| `description` | no | One-line summary shown by the registry |
| `authors` | no | List of author strings |
| `license` | no | License identifier, such as `"MIT"` |
| `entrypoint` | no | Executable entry file; default `main.mpl` |

Mesh ignores unknown `[package]` keys and top-level tables. The `[native]`
table declares [native libraries](/docs/native-packages/). The `[cluster]`
table holds [autonomous-cluster deployment policy](/docs/autonomous-clusters/)
and rejects unknown keys, including the removed `enabled` and `declarations`.

The manifest supports registry, git, and path dependencies:

```toml
[dependencies]
"your-login/your-package" = "1.0.0"
widget = { version = "2.1.0" }
my_lib = { path = "../my_lib" }
some_pkg = { git = "https://github.com/user/some_pkg", tag = "v1.0.0" }
```

Registry versions must be exact. Git selectors include `rev`, `branch`,
and `tag`. See [Declare dependencies](/docs/packages/#declare-dependencies)
for version and ref selection.

### Lockfile

`mesh.lock` records exact registry versions and checksums, git commits, and
local paths. Resolve dependencies with these commands in either order:

```bash
meshc deps
meshpkg install
```

Commit `mesh.lock`. `meshc build` never fetches missing code. See
[Install and lock](/docs/packages/#install-and-lock) for resolution details.

## Build projects

Compile a project directory to a native executable:

```bash
meshc build .
./output
```

The directory must contain `main.mpl` or the entrypoint named in
`[package].entrypoint`. Without `fn main()` there, an executable build fails
with "`main.mpl` has no `fn main()`". For programs without dependencies,
`mesh.toml` is optional.

Mesh compiles the directory's `.mpl` files recursively, excluding hidden
paths, top-level `tests/`, `*.test.mpl`, and `*.test-support.mpl` files.

The default output for `.` is `./output`, or `apps/api/api` for a named
directory such as `apps/api`. Set an explicit name in scripts:

```bash
meshc build . --output my_app
./my_app
```

Build options:

| Option | Behavior |
| --- | --- |
| `--opt-level 0` | Debug/default optimization |
| `--opt-level 1` | LLVM `O1` |
| `--opt-level 2` | Release optimization (`O2`); higher values also mean `O2` |
| `--emit-llvm` | Write a `.ll` file next to the executable |
| `-o, --output <path>` | Choose the executable path |
| `--target <triple>` | Generate and link for an explicit target triple |
| `--artifact <kind>` | `executable` (default), `staticlib`, or `cdylib`; see [Library Builds](/docs/library-builds/) |
| `--json` | Emit newline-delimited JSON diagnostics |
| `--no-color` | Disable color in human-readable diagnostics |
| `--plaintext-report <path>` | After the build, write the [plaintext report](#plaintext-report) there |

The build prints `  Compiled: <path>` (and `  LLVM IR: <path>` with
`--emit-llvm`) to standard error. It colors human-readable diagnostics only
on a terminal with `NO_COLOR` unset.

### Plaintext report

List every `declassify` call and `@display` export in a project
(see [Plaintext](/docs/type-system/#plaintext)):

```bash
meshc plaintext-report .                                  # print it
meshc plaintext-report . --output plaintext-report.json   # write it
meshc plaintext-report . --check plaintext-report.json    # compare with a committed one
```

The report is JSON sorted by file and line. Identical source produces
identical bytes. `--check` exits 1 for an added
site (``+ declassify in `f` (main.mpl): reason``) or a removed site (`-`),
but ignores line-number changes. Commit the report and check it in CI to
review changes to disclosures. The command type-checks like `meshc build`
and fails on the same errors.

### Check and explain diagnostics

`meshc check [path]` parses and type-checks a project or file without
generating a binary. The default path is the current directory. Add
`--tests` to check test files without running them, or `--json` for
machine-readable diagnostics. Like `meshc test`, `meshc check --tests` resolves
the nearest enclosing directory containing `mesh.toml`. It reports `M0001`
if no project root exists.

`meshc explain` lists diagnostic codes. Pass a code or kebab-case name for a
repair and examples. With `--json`, it writes the catalog or selected entry
to standard output.

### JSON diagnostics

With `--json`, the v2 diagnostic stream writes one object per line to
standard error. For `let x :: Int = "abc"` in `fn main()` in `main.mpl`,
`meshc build . --json` reports:

```json
{"code":"E0001","severity":"error","message":"type mismatch: expected `Int`, found `String`","file":"./main.mpl","spans":[{"start":21,"end":27,"label":"expected Int from annotation","file":"./main.mpl","line":2,"col":9,"end_line":2,"end_col":15}],"fix":"Convert the value (`Int.to_float(...)`, `Some(...)`, `Ok(...)`), change it, or change the annotation so both sides name one type.","line":2,"col":9,"name":"type-mismatch","category":"semantic","notes":[],"guide":{"explain":"meshc explain E0001","skill":"references/diagnostics.md#e0001","topic":"types"},"docs_url":"https://meshlang.dev/docs/errors/#e0001","edits":[]}
```

| Fields | Meaning |
| --- | --- |
| `code`, `name`, `severity`, `category` | Stable ID, kebab-case name, severity, and diagnostic family. |
| `message`, `fix`, `notes` | The problem, a non-null repair string, and an array of extra details. |
| `file`, `line`, `col` | Primary location. Invocation-level diagnostics have an empty `file`. Unknown lines and columns are `null`. |
| `spans` | The primary span followed by related spans. Each span names its own file and carries start and end positions and a label. |
| `guide`, `docs_url` | The `meshc explain` command, local skill reference, optional guide topic, and website entry. |
| `edits` | Suggested edits, each with `file`, `start`, `end`, `replacement`, and `applicability`. |

Offsets are zero-based UTF-8 bytes, with exclusive end positions. Lines and
columns are one-based. Columns count Unicode scalar values. Apply
`machine-applicable` edits only to the source that produced them. Review
`maybe-incorrect` edits first.

Failed commands exit 1. A failed build emits individual diagnostic codes
with no JSON summary object. Unparseable `meshc` or `meshpkg` arguments give `X0001`
in either format and exit 2. `--help` and `--version` print to standard
output and exit 0. The [diagnostic catalog](/docs/errors/) covers syntax (`P`),
semantic errors and warnings (`E`, `W`), lint (`L`), project and cluster
configuration (`M`, `CFG`), verification (`V`), build and linking (`B`),
internal compiler diagnostics (`I`), runtime (`R`), tests (`T`), and
command-line tools (`X`). Run `meshc explain <CODE>` to look up any active code.

Example build commands:

```bash
meshc build . --opt-level 2 --emit-llvm --output dist/my_app
meshc build . --target x86_64-unknown-linux-gnu --output dist/my_app-linux
```

`--target` selects code generation and native-package archives. Supply the
cross-linker, sysroot, C runtime, and system libraries separately. Native
dependencies need an archive with a checksum for the exact target.
See [Native Packages](/docs/native-packages/).

The linker depends on the target:

| Target | Linker |
| --- | --- |
| macOS, Linux, and other Unix-like triples | `cc` |
| `*-apple-ios`, `*-apple-ios-sim` | `xcrun --sdk iphoneos` (`iphonesimulator` for `-sim`) |
| `*-linux-android` | `<triple>26-clang` and `llvm-ar` from the NDK in `ANDROID_NDK_HOME` or `ANDROID_NDK_ROOT` |
| `*-windows-msvc` | `clang.exe` from `LLVM_SYS_211_PREFIX\bin`, or `clang` on `PATH` |

Mesh rejects other Windows triples. A cross build needs a Mesh runtime for
that target. Mesh searches `lib/<triple>/` beside the installed toolchain, then
Cargo's `<triple>/release` and `<triple>/debug` target directories.
See [compiler environment variables](/docs/environment-variables/#compiler-and-tools)
for `CARGO_TARGET_DIR`, `MESH_RT_LIB_PATH`, and `MESH_TEST_RT_LIB_PATH`.

### Resolve git and path dependencies

Resolve git and path dependencies from the project root:

```bash
meshc deps
```

Pass another project directory when needed:

```bash
meshc deps apps/api
```

`meshc deps` resolves transitive git and path dependencies, checks out git
packages in `.mesh/deps/<name>/`, and updates `mesh.lock` without changing registry
entries. Local path dependencies are recorded with their resolved path in
`source` and `revision = "local"`. The command prints
`Resolved N dependencies` or `No dependencies`.
If the manifest is no newer than the lockfile and all checkouts exist, it
fetches nothing and prints `Dependencies up to date`.

Building before a checkout exists fails with `M0103` ("Git dependency
`name` is not fetched at '...'"). Resolving a dependency name from two
different sources, or a dependency cycle, fails. For mixed projects run both
resolvers:

```bash
meshc deps
meshpkg install
```

## Database migrations

Generate a PostgreSQL migration from the project root:

```bash
meshc migrate generate create_users
```

Names may contain lowercase ASCII letters, digits, and underscores. The
generated `migrations/YYYYMMDDHHMMSS_create_users.mpl` contains public
`up` and `down` functions returning `Ok(0)`, with commented-out
`Migration.*` and `Pg.*` examples. Fill them in:

```mesh
pub fn up(pool :: PoolHandle) -> Int!String do
  Migration.create_table(pool, "users", [
    "id:UUID:PRIMARY KEY",
    "email:TEXT:NOT NULL UNIQUE"
  ])?
  Ok(0)
end

pub fn down(pool :: PoolHandle) -> Int!String do
  Migration.drop_table(pool, "users")?
  Ok(0)
end
```

Set `DATABASE_URL` for status, apply, and rollback:

```bash
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/my_app

meshc migrate status
meshc migrate up
meshc migrate down
```

From elsewhere, put the project path before the action:

```bash
meshc migrate apps/api status
meshc migrate apps/api up
```

| Action | Behavior |
| --- | --- |
| `generate <name>` | Create a UTC timestamped migration; no database connection is needed |
| `status` | Show applied and pending files |
| `up` | Compile and run all pending migrations in timestamp order |
| `down` | Compile and run `down` for the most recently applied migration |
| no action | Same as `up` |

The runner maintains `_mesh_migrations` (`version BIGINT PRIMARY KEY`,
`name`, `applied_at`). It recognizes only `migrations/<digits>_<name>.mpl`.
Each migration compiles alone with a generated `main`, so it cannot import
project modules. Its pool has one to two connections
(`Pool.open(url, 1, 2, 5000)`). Without `DATABASE_URL`, `status`, `up`, and
`down` fail with `DATABASE_URL environment variable is required`.
`down` needs the original source file. Use `Migration.*` for portable DDL
and `Pg.*` for PostgreSQL-only features. See [Databases](/docs/databases/).

## Cluster operator commands

Every cluster command targets a runtime node as `name@host:port`. Read-only
commands are:

| Command | Result |
| --- | --- |
| `meshc cluster status <target>` | Membership and authority summary |
| `meshc cluster snapshot <target>` | Complete operator runtime snapshot |
| `meshc cluster continuity <target> [request-key]` | One continuity record, or a recent-record list |
| `meshc cluster diagnostics <target>` | Recent failover and continuity diagnostics |
| `meshc cluster capacity <target>` | Desired, observed, Ready, and draining capacity |
| `meshc cluster pressure <target>` | Cluster/per-node pressure and dominant signals |
| `meshc cluster routing <target>` | Eligibility, load reports, and reservations |
| `meshc cluster scaling <target>` | Scheduler and horizontal scaling state |
| `meshc cluster events <target>` | The same ordered log as `diagnostics`: control, drain, scaling, startup, and continuity transitions |
| `meshc cluster explain <target> <request-key>` | Retained placement and current candidates |

All read commands accept `--cookie-file <path>` (otherwise
`MESH_CLUSTER_COOKIE`), `--timeout-ms <number>` (default `5000`), and
`--json`. Continuity lists, diagnostics, and events also accept
`--limit <number>`. A continuity query with a request key rejects `--limit`.

Cookie and operator-key files must be non-blank, regular files (no symlinks)
with no group or other permission bits (mode `0600`). Environment fallbacks
must also be non-blank.

Authenticated mutation commands are:

```bash
meshc cluster autoscale pause <target> --reason "investigating"
meshc cluster autoscale resume <target> --reason "resolved"
meshc cluster scale <target> <worker-count> --reason "planned load"
meshc cluster drain <target> <node-id> --reason "maintenance"
meshc cluster cancel-drain <target> <node-id> --reason "maintenance cancelled"
```

Mutation options:

| Option | Default or purpose |
| --- | --- |
| `--cookie-file <path>` | Otherwise `MESH_CLUSTER_COOKIE` |
| `--operator-key-file <path>` | Otherwise `MESH_OPERATOR_KEY` |
| `--cluster-id <id>` | `mesh` |
| `--actor <identity>` | `meshc`; retained in the audit event |
| `--reason <text>` | `operator request`; retained in the audit event |
| `--sequence <number>` | Explicit monotonic value for automation; otherwise current microseconds |
| `--timeout-ms <number>` | Bound the remote request; default `5000` |
| `--json` | Machine-readable result |

Signed mutation requests expire after 30 seconds. Use owner-only files or
[environment variables](/docs/environment-variables/#cluster-cli-and-proofs);
there are no literal secret flags. Follow [Cluster Operations](/docs/cluster-operations/)
before changing live capacity or drain state.

## Proof commands

`meshc proof` exposes four separate repository-owned gates:

| Command | Purpose |
| --- | --- |
| `docker-autoscaling` | Test autoscaling and failover locally with Docker and PostgreSQL |
| `continuity-soak` | Bounded-retention soak; release default is 24 hours |
| `autonomous-performance` | Deterministic performance budgets |
| `autonomous-chaos` | Repeated deterministic fault/model suite |

### Docker autoscaling

```bash
meshc proof docker-autoscaling
```

Options:

- `--keep-running` retains the topology after evidence collection;
- `--evidence-dir <path>` chooses the evidence directory;
- `--no-build` reuses existing proof images;
- `--start-only` starts a healthy topology without fault injection; and
- `--connection-file <path>` writes an owner-only connection manifest and
  requires `--start-only`.

See [Distributed Proof](/docs/distributed-proof/) for prerequisites, topology,
assertions, and evidence.

### Deterministic and soak gates

```bash
meshc proof autonomous-performance \
  --iterations 10000 \
  --budget proof/autonomous-gates/performance-budget.json

meshc proof autonomous-chaos --rounds 5

meshc proof continuity-soak
```

All three accept `--evidence-dir` (default `target/proof/<kind>/<unix-millis>`).

| Command | Additional options and defaults |
| --- | --- |
| Performance | `--iterations 10000`, `--budget proof/autonomous-gates/performance-budget.json` |
| Chaos | `--rounds 5` (1–100) |
| Soak | `--duration-seconds 86400`, `--cycle-millis 100`, `--allow-short` |

A soak under 24 hours requires `--allow-short` and cannot qualify a release.
Proof deadlines are multiplied by 3 on up to four CPUs, 2 on five to eight,
and 1 above that. Override with `MESH_PROOF_TIME_SCALE` (1–10).

## Test Runner

Run tests from a project, a directory inside it, or a single `*.test.mpl` file:

```bash
meshc test .
meshc test tests
meshc test tests/example.test.mpl
```

The path defaults to the current directory and must be inside a project with
`mesh.toml`. The runner skips hidden directories and `target/`, compiles and
runs each test file independently, and prints the results:

```
  ✓ arithmetic is correct
  ✗ string operations > length
    assert_eq failed: String.length("hello") == 4
      left:  5
      right: 4

Failures:
  ✗ string operations > length
    assert_eq failed: String.length("hello") == 4
      left:  5
      right: 4

1 failed, 1 passed in 0.00s

1 test file failed, 0 passed in 1.52s
```

Output is colored on a terminal unless `NO_COLOR` is set. Any failed test,
compile error, or empty suite (`T0103`) exits 1. An all-pass suite exits 0,
even if a test reports an intentional actor crash. Test failures also print
diagnostics to standard error, in JSON lines with `--json`. See
[Running Tests](/docs/testing/#running-tests) for output and diagnostic codes.

For compact output (`.` for pass, `F` for fail, then failures):

```bash
meshc test . --quiet
```

`meshc test --coverage` exits with an error.

See [Testing](/docs/testing/) for assertions, grouping, mock actors, and
receive expectations. For `*.test-support.mpl` fragments that expose private
helpers to tests only, see [Private module test support](/docs/testing/#private-module-test-support).

## Formatter

Format one file:

```bash
meshc fmt main.mpl
```

Format a directory recursively:

```bash
meshc fmt .
```

Check formatting without changing files:

```bash
meshc fmt --check .
```

The path is required. The formatter skips hidden files and directories,
including `.git` and packages under `.mesh`. Override the default 100-column
width and two-space indent:

```bash
meshc fmt . --line-width 120 --indent-size 4
meshc fmt . --check --line-width 120 --indent-size 4
```

The formatter uses the concrete syntax tree and the Wadler-Lindig algorithm.
It preserves comment placement, rewrites whitespace and indentation, moves
`;`-separated statements onto separate lines, and may drop trailing commas.
Formatting is idempotent and preserves meaning. Files it cannot reproduce
exactly (`I0001`) or parse (`P` codes) fail the entire run before any writes.

`meshc fmt` prints `Formatted N file(s)`, counting every file it reads.
`--check` writes nothing and exits 1 if any file would change, reporting
`X0201` for each on standard error (JSON lines with `--json`).

### Example

Before formatting:

```mesh
fn add(a,b) do
a+b
end
```

After `meshc fmt`:

```mesh
fn add(a, b) do
  a + b
end
```

### Format on Save

In VS Code, enable format on save with the Mesh extension. In Neovim, use
the pack’s LSP formatting hook. For other editors, configure a save hook
that runs `meshc fmt <file>`.

Formatting through the language server uses the editor's tab size as the
indent and a 100-column width, and leaves a document with parse errors
unchanged.

## Linter

Check for readability issues:

```bash
meshc lint .
```

The path is a `.mpl` file or directory (default `.`, recursive). Findings
are `L` warnings from the [error index](/docs/errors/), printed with a tally
to standard error in the build diagnostic format. Any finding exits 1, so
you can use lint alongside `meshc fmt --check` in CI. Invalid source reports
parse errors (`P` codes) instead of lint findings.

```text
[L0004] Warning: comparison with the Bool literal `true`
   ╭─[ ./main.mpl:3:6 ]
   │
 3 │   if ready == true do
   │      ──────┬──────
   │            ╰──────── the same as `ready`
   │
   │ Help: Replace the comparison with `ready`.
───╯
  = L0004: meshc explain L0004 · skill diagnostics.md#l0004 · https://meshlang.dev/docs/errors/#l0004
warning: 1 warning (L0004)
```

| Code | Reports | Write instead |
|------|---------|---------------|
| [`L0001`](/docs/errors/#l0001) `deep-nesting` | `if`, `case`/`match`, `for`, `while`, `receive`, or a closure nested more than four levels deep in one function | A helper function, an early `return`, or `?` in place of a `case` that only passes an error on |
| [`L0002`](/docs/errors/#l0002) `collapsible-else-if` | An `else` whose whole body is a single `if` | `else if` |
| [`L0003`](/docs/errors/#l0003) `pass-through-arm` | An arm that returns exactly what it matched, such as `Ok(value) -> Ok(value)` | The pattern on its own: `Ok(value)` |
| [`L0004`](/docs/errors/#l0004) `bool-comparison` | A comparison with `true` or `false`, such as `ready == true` or `done != false` | The value itself, or `not` it |

Nesting starts at each named function, service handler, `terminate` clause,
actor body, or top-level `test`, `describe`, `setup`, or `teardown` block.
An `else if` chain adds no levels beyond its first `if`. A trailing
`do |x| ... end` closure adds one. The outermost violation is labelled with
its enclosing levels. Fixing it may reveal another.

`pass-through-arm` requires the pattern alone to compile as the value: a
name, literal, or constructor of those. Tuple and list patterns such as
`(0, b) -> (0, b)` are exempt.

`meshc lint --json` writes only [JSON diagnostics](#json-diagnostics) to
standard error, one per finding, and nothing to standard output. The LSP
reports the same findings and offers the machine-applicable
`bool-comparison` edit as a quick fix. Lint skips hidden files and directories.
There are no lint-specific options, configuration file, or suppression comments.

## REPL

Evaluate expressions and definitions interactively:

```bash
meshc repl
```

For example:

```
mesh> 1 + 2
3 :: Int

mesh> let answer = 40
Defined: answer

mesh> answer + 2
42 :: Int

mesh> fn double(x) do
  ...   x * 2
  ... end
Defined: double :: (Int) -> Int

mesh> double(21)
42 :: Int
```

The REPL parses, type-checks, lowers to MIR, and JIT-compiles each expression
with LLVM. It prints `Int`, `Bool`, `Float`, and `String` (quoted, as in
`"ab" :: String`) values directly. It omits the result line for `Unit` values.
`Bytes`, collections, and structs are shown using
readable `inspect` formatting (for example, `Bytes(6869) :: Bytes`).
Values that do not support inspection, such as functions, use a type and
address placeholder. Use `println`, `inspect`,
`Bytes.to_hex`, or a package-specific renderer for explicit formatting.

The REPL keeps input starting with `fn`, `def`, `let`, `type`, `struct`,
`module`, `actor`, `service`, `interface`, `trait`, `impl`, or `supervisor`
as a definition for the session. It evaluates other input.

The REPL initializes the actor runtime, but it does not replace a project build
for manifest-gated native packages or deployment configuration.

### REPL Commands

| Command | Shorthand | Description |
|---------|-----------|-------------|
| `:help` | `:h` | Show available commands |
| `:type <expr>` | `:t` | Show the inferred type without evaluating |
| `:quit` | `:q` | Exit the REPL |
| `:clear` | | Clear the screen |
| `:reset` | | Reset session (clear all definitions and history) |
| `:load <file>` | | Type-check a Mesh source file and keep its definitions; nothing in it runs |

### Multi-line Input

Incomplete input switches to the `...` prompt until blocks are balanced:

```
mesh> fn greet(name) do
  ...   println("Hello, ${name}!")
  ... end
Defined: greet :: (String) -> Unit

mesh> greet("world")
Hello, world!
```

Input history is loaded from and saved to `~/.mesh_repl_history` when `HOME`
is set. `Ctrl-C` cancels the current input without exiting; `Ctrl-D`,
`:quit`, and `:q` exit.

## meshpkg — Package Registry CLI

The [Packages and Registry guide](/docs/packages/) covers the dependency
workflow, publishing rules, and package APIs. Every registry-aware command
uses `https://api.packages.meshlang.dev` unless you pass `--registry <url>`.

### Authentication

Open [the package publishing page](https://packages.meshlang.dev/publish), sign
in with GitHub, and save the generated token:

```bash
meshpkg login --token <your-token>
```

Without `--token`, login prompts on standard input. It stores the token in
owner-only `~/.mesh/credentials` under `[registry]` as `token = "..."`.
`meshpkg publish` sends it as a bearer token. Use `--registry` only with a
registry you trust.

### Publishing a Package

Publish the current directory as a package:

```bash
meshpkg publish
```

The client reads `mesh.toml` and uploads a checksummed `.tar.gz` archive.
Package scope must match your authenticated GitHub login (such as
`your-login/your-package`). Versions are immutable (duplicate publish
returns HTTP 409) and uploads cannot exceed 50 MiB.

See the [publishing rules](/docs/packages/#publish-a-package) for archive
contents, including selected [law files](/docs/laws-and-proofs/#choose-which-laws-to-check),
native libraries, and excluded paths. The archive keeps package-relative
`.mpl` paths, including an override entrypoint, but omits `README.md`.

Target another compatible registry with `--registry`:

```bash
meshpkg publish --registry https://registry.example.com
```

### Installing a Package

Install one package's latest release:

```bash
meshpkg install your-login/your-package
```

Named install verifies the SHA-256 checksum, extracts to
`.mesh/packages/<name>@<version>/`, and updates mesh.lock to pin the version.
It does not edit mesh.toml.
Add the dependency yourself to keep it in the manifest.
To pin a specific version, declare it in `mesh.toml`.

Install all declared registry dependencies:

```bash
meshpkg install
```

With no name, install reuses checksums for matching lock entries and
resolves changed versions. Each package has only one installed version.
`meshc build` compiles every installed package, declared or not. For details,
see [Install and lock](/docs/packages/#install-and-lock).

### Searching

Search by name or keyword:

```bash
meshpkg search json
```

The output is a `NAME`, `VERSION`, `DESCRIPTION` table.

Every meshpkg command except `update` accepts global `--json`:

```bash
meshpkg --json search json
meshpkg --json install
```

| Command | JSON on standard output |
| --- | --- |
| `search` | `[{"name", "version", "description"}]` |
| `install` | `{"status": "ok", "lockfile": "mesh.lock"}` |
| `install <name>` | `{"status": "ok", "name", "version", "lockfile": "mesh.lock", "manifest_changed": false}` |
| `publish` | `{"status": "ok", "name", "version", "sha256"}` |
| `login` | `{"status": "ok", "message"}` |

Failures exit 1 with one [diagnostic](#json-diagnostics) on standard error.
Invalid arguments exit 2 with `X0001`. `meshpkg update` delegates to the
installer and rejects `--json` with `X0001` and exit 1.

### mesh.toml with Registry Dependencies

Registry dependencies require exact versions. Quote TOML keys for scoped
names containing `/`. See the [manifest example](#project-manifest).

Browse and search available packages at [packages.meshlang.dev](https://packages.meshlang.dev).
See [Packages and Registry](/docs/packages/) for the shipped `mesh-borsh`,
`mesh-anchor`, and `mesh-solana` APIs.

## Language Server (LSP)

Start the language server (LSP):

```bash
meshc lsp
```

The server uses JSON-RPC over standard input and output.
`meshc lsp` takes no arguments; do not pass `--stdio`.

### LSP capabilities

| Feature | Description |
|---------|-------------|
| **Diagnostics** | Project, syntax, type, and lint diagnostics as you edit |
| **Quick fixes** | Code actions that apply a diagnostic's suggested edits |
| **Hover** | Inferred type of the expression under your cursor |
| **Go-to-definition** | Jump to definitions in the current document |
| **Completion** | Keywords, built-in types, snippets, and names visible in the current scope |
| **Document symbols** | Functions, types, and other declarations for editor outline/symbol views |
| **Document formatting** | Format the current document through the same formatter used by `meshc fmt` |
| **Signature help** | Parameter hints for function calls, including active-parameter tracking |

The server takes full-document updates. It checks unsaved edits in their
`mesh.toml` project, including path dependencies, Git dependencies, and
installed packages. It checks standalone files individually and lints files
that parse.

For small, successfully type-checked sources, the compiler also runs
source-only build declaration checks for clustered route counts and duplicate
`@export` symbols. A bounded diagnostic worker checks captured project inputs
in a separate process. The worker can check the original project frontend and
ordinary proof-free executable preparation before emission. With the
native build backend, the worker can also check supported closed,
first-order embedded theorems in the original project. Imported,
dependent, and other unsupported embedded proof forms remain deferred.
If exactly one root-owned test file is open and captured, the worker can
check that test's
frontend without replacing original project diagnostics. The worker can
also check ordinary proof-free test preparation for a default entrypoint.
Tests with support fragments, nondefault entrypoints, or other unsupported
inputs remain partially checked.

VS Code attaches the server to `.law` files using language ID `mesh-law`,
including unsaved buffers. The server checks written law syntax. The worker
can also discover, bind, and check supported plain standalone laws with the
native checker. Named, embedded, contextual, and other unsupported proof
forms remain outside this diagnostic pass.

The language-server log reports partial coverage and deferred work. Run
`meshc build`, `meshc test`, and `meshc verify` for authoritative results.
The editor does not emit or link artifacts, invoke external checkers, or
execute user code.

The server publishes diagnostics to the files they concern. Editing one
file can refresh or clear diagnostics in others. Diagnostics
include `help:` for the repair, `note:` for notes, `code_description` linking
to the catalog, and `related_information` for secondary labels, even across
files. Project-wide export checks, such as duplicate public functions
(`E0103`), run after individual modules pass type checking.

The `QuickFix` code action applies applicable diagnostic edits together.
Editors can prefer it when all edits are `machine-applicable`.

Completion has no trigger characters, so request it explicitly or let the
editor ask as you type. Signature help triggers on `(` and `,`.
Document symbols include functions, structs, sum types, type aliases,
modules, actors, services and their call and cast handlers, supervisors,
interfaces, impls, and top-level `let` bindings. References, rename,
workspace symbols, and semantic tokens are unsupported.

### LSP client configuration

Configure an LSP client to start this command over standard input and output.

```json
{
  "command": "meshc",
  "args": ["lsp"]
}
```

## Editor Support

### Support tiers

| Support | Editors | Integration |
| --- | --- | --- |
| First-class | VS Code and Neovim | Install the Mesh extension or Neovim pack for highlighting, formatting, and LSP support. |
| Best-effort | Emacs, Helix, Zed, Sublime Text, TextMate, and other editors | Configure the language server or import the TextMate grammar yourself. |

### Syntax-highlighting model

VS Code and this site share a TextMate grammar. Neovim uses Vim syntax.
Both highlight Mesh programs, embedded proofs, and standalone `.law` files.

Highlighting is lexical. A name can have the same color as a built-in even
when it refers to a local variable. Some function declarations look like
constructor patterns and receive the same color. An unterminated multiline
token can affect highlighting through the end of the file. Check the LSP
diagnostic for its location. Mesh ships no Tree-sitter grammar or semantic
token provider.

### VS Code

#### VS Code features

- Syntax highlighting through the shared TextMate grammar.
- Line and nested-block comment commands, bracket matching, auto-closing
  pairs, and automatic indentation and folding of multiline `do`/`end` blocks.
- Automatic `meshc lsp` startup and all [LSP capabilities](#lsp-capabilities).

#### VS Code installation

Install Mesh first, then install
[Mesh Language from the VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=OpenWorthTechnologies.mesh-lang).

To build from source instead:

```bash
cd tools/editors/vscode-mesh
npm install
npm run compile
npm run package
```

Install the resulting `dist/mesh-lang-<version>.vsix` into your local profile:

```bash
npm run install-local
```

Or open `tools/editors/vscode-mesh/` in VS Code and press F5 to launch an
Extension Development Host.

#### VS Code configuration

| Setting | Default | Description |
|---------|---------|-------------|
| `mesh.lsp.path` | `"meshc"` | Path to the `meshc` binary (must be in PATH, or provide an absolute path) |

Without an explicit override, the extension checks workspace-local
`target/debug/meshc` and `target/release/meshc`, then `~/.mesh/bin`,
`/usr/local/bin`, `/opt/homebrew/bin`, and finally `PATH`.

### Neovim

The pack at `tools/editors/neovim-mesh/` requires **Neovim 0.11+**.

#### Neovim installation

Install Mesh first, then place `tools/editors/neovim-mesh/` on an active
`packpath` as `pack/*/start/mesh-nvim`:

```bash
mkdir -p "${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/pack/mesh/start"
ln -s \
  "/absolute/path/to/mesh-lang/tools/editors/neovim-mesh" \
  "${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/pack/mesh/start/mesh-nvim"
```

Open a `*.mpl` file to load syntax and automatically attach `meshc lsp` if
available. Standalone `*.law` files load syntax without the language server.
Use `meshc verify` for law diagnostics.

Override binary discovery with either:

```lua
vim.g.mesh_lsp_path = "/absolute/path/to/meshc"
```

```lua
require("mesh").setup({ lsp_path = "/absolute/path/to/meshc" })
```

Binary discovery follows the [VS Code search paths](#vs-code-configuration).
Project root selection prefers `mesh.toml`, then root `main.mpl`, then `.git`.
Otherwise the client attaches in single-file mode.

<span id="verification"></span>
In a `.mpl` buffer, run `:lua =vim.lsp.get_clients({bufnr = 0})` to list attached clients.

### Best-effort editors

Use the [LSP client configuration](#lsp-client-configuration) for diagnostics
and completion. Editors with TextMate support can load
`tools/editors/vscode-mesh/syntaxes/mesh.tmLanguage.json` for highlighting.

<span id="routine-compatibility-workflow"></span><span id="release-assembly-runbook"></span>
For release packaging and verification, see the [contributor guide](https://github.com/hyperpush-org/mesh-lang/blob/main/CONTRIBUTING.md#releasing).

## Tool Summary

| Tool | Command | Description |
|------|---------|-------------|
| Compiler | `meshc build <dir>` | Compile a project to a native executable, or with `--artifact` to a static or dynamic library |
| Plaintext report | `meshc plaintext-report [dir] [--output <file> \| --check <file>]` | List every `declassify` and `@display` export; `--check` fails on an unreviewed change |
| Project scaffolding | `meshc init [--clustered \| --template todo-api --db <backend>] <name>` | Create hello-world, clustered, SQLite Todo, or PostgreSQL Todo projects |
| Source dependencies | `meshc deps [dir]` | Resolve git/path dependencies, fetch git checkouts, and write lock entries |
| Registry dependencies | `meshpkg install [name]` | Install all declared exact registry dependencies or one latest named package |
| Migrations | `meshc migrate [dir] [up \| down \| status \| generate]` | Generate and run PostgreSQL migrations |
| Formatter | `meshc fmt <path>` | Recursively format Mesh source or use `--check` in CI |
| Frontend check | `meshc check [path] [--tests]` | Parse and type-check a project or file without building it |
| Diagnostic catalog | `meshc explain [CODE] [--json]` | Look up repairs and examples |
| Linter | `meshc lint [path]` | Report deep nesting and other code that reads worse than it needs to; fails when it finds anything |
| Test Runner | `meshc test [path]` | Run `*.test.mpl` files from a project root, tests directory, or specific test file |
| REPL | `meshc repl` | Interactive LLVM JIT evaluation |
| Language Server | `meshc lsp` | Diagnostics, hover, navigation, completion, symbols, formatting, signature help, and quick fixes over stdio JSON-RPC |
| Cluster operations | `meshc cluster <command>` | Inspect or mutate runtime-owned cluster state |
| Release gates | `meshc proof <command>` | Run Docker, chaos, performance, and continuity proof commands |
| Toolchain update | `meshc update` or `meshpkg update` | Refresh both installed commands |
| Offline guide | `meshc guide [topic]` | Read guidance from the running compiler |
| Coding tool setup | `meshc skills setup` | Choose hosts and install the Mesh skill |
| Skill refresh | `meshc skills refresh` | Update eligible account copies of the Mesh skill |
| [Verification](/docs/laws-and-proofs/) | `meshc verify [dir]` | List or verify laws and proofs for pure code |
| Package CLI | `meshpkg <login \| publish \| install \| search \| update>` | Authenticate with and use a registry |
| VS Code Extension | Marketplace or VSIX | First-class VS Code host for the shared grammar and Mesh LSP |
| Neovim Pack | Native package runtime | First-class Neovim host for classic syntax and `meshc lsp` |

## Next Steps

- [Testing](/docs/testing/) -- write and run tests with `meshc test`
- [Laws and Proofs](/docs/laws-and-proofs/) -- verify pure code against laws and proofs
- [Packages and Registry](/docs/packages/) -- resolve, install, publish, and use packages
- [Native Packages](/docs/native-packages/) -- build and consume ABI 1 packages
- [Standard Library](/docs/stdlib/) -- Crypto, Encoding, and DateTime modules
- [Language Basics](/docs/language-basics/) -- core language features and syntax
- [Distributed Actors](/docs/distributed/) -- building distributed systems with Mesh
