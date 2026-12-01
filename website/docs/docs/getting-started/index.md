---
title: Getting Started
description: Install Mesh, run Hello World, and choose a starter project.
---

# Getting Started

Install Mesh and build a program that prints `Hello, World!`.

## Installation

Use the documented installer scripts to install both `meshc` and `meshpkg`.
Run the guided installer to choose options before installing. If the installer
has no usable interactive terminal, it installs with default options.
Use the arrow keys and Enter to install with the defaults or to customize the
release version, PATH configuration, and optional coding-tool setup. The
installer shows its plan before it changes any files.

**macOS and Linux** (x86_64 or arm64, GNU libc on Linux)

```bash
sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --
```

**Windows** (x86_64, PowerShell)

```powershell
& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))
```

The installers put executables in `~/.mesh/bin` and runtime libraries in
`~/.mesh/lib`. On Windows, both directories are under `%USERPROFILE%\.mesh`.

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

See the [machine-readable Mesh guide](/llms.txt) for links to the language
and tool references.

With either guided or agent installation, compiler versions that default to
native verification need neither Z3 nor Lean for ordinary checks of admitted
laws and proofs with `meshc verify` or embedded proofs with `meshc build` and
`meshc test`. These proof checks work offline after installation. Older compiler
versions retain their documented behavior. The external reference backend
remains an explicit, optional choice on native-by-default versions; see
[Laws and Proofs](/docs/laws-and-proofs/).

### Verify the install

Both commands should print a version number.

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

### Read the guide and set up your coding tools

Run `meshc guide` to browse the offline guide, or open a topic with
`meshc guide syntax` or `meshc guide testing`. If your compiler doesn't
recognize `guide`, [build from source](#alternative-build-from-source).

To install the Mesh skill later, run `meshc skills setup`, choose your tools
and account or project scope, then confirm the directories.

For an optional unattended project skill setup, run the following from your
project directory. Use `codex` or another supported target from
`meshc skills setup --help`.

```bash
meshc skills setup --yes --target codex
```

[Skill setup and upgrades](/docs/tooling/#read-the-offline-guide-and-install-the-mesh-skill)

### Alternative: Build from source

For development or another platform, install Rust, LLVM 21, `clang`, and the
target's linker and system libraries. Set `LLVM_SYS_211_PREFIX` to your LLVM
installation if it differs from the Apple Silicon Homebrew default.

```bash
git clone https://github.com/hyperpush-org/mesh-lang.git
cd mesh-lang
export LLVM_SYS_211_PREFIX=/path/to/llvm-21
cargo install --path compiler/meshc
cargo install --path compiler/meshpkg
```

Cross-compiling also requires the target linker and sysroot in addition to
`rustup target add`.

## Hello World

Create the project and enter its directory.

```bash
meshc init hello
cd hello
```

Replace `main.mpl` with this program.

```mesh
fn main() do
  println("Hello, World!")
end
```

Build and run it.

```bash
meshc build .
./output
```

The program prints `Hello, World!`. To name the executable, use
`meshc build . --output hello`. To change the entrypoint from `main.mpl`,
set `entrypoint = "lib/start.mpl"` under `[package]` in `mesh.toml`.

## Choose your next starter

| Project | Create it | What you get |
| --- | --- | --- |
| [Two-node cluster](/docs/getting-started/clustered-example/) | `meshc init --clustered hello_cluster` | `@cluster` work in `work.mpl`, startup through `Node.start_from_env()`, and inspection with `meshc cluster`. |
| [Local SQLite Todo API](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-sqlite/README.md) | `meshc init --template todo-api --db sqlite todo_api` | A single-node API with actor-backed write rate limiting and package tests. |
| [Shared PostgreSQL Todo API](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-postgres/README.md) | `meshc init --template todo-api --db postgres shared_todo` | Migrations, a `DATABASE_URL`, clustered reads, and idempotent `POST /todos`. Health checks and keyless `PUT` and `DELETE` stay local. |

## What's Next?

- Learn [language basics](/docs/language-basics/), the [type system](/docs/type-system/), [laws and proofs](/docs/laws-and-proofs/), or [actor concurrency](/docs/concurrency/).
- Use the [package registry](/docs/packages/) or link [native packages](/docs/native-packages/).
- Configure [cluster routing and capacity](/docs/autonomous-clusters/).
