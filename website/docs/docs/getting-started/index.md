---
title: Getting Started
description: Install Mesh, run Hello World, and choose a starter project.
---

# Getting Started

Install Mesh and build a program that prints `Hello, World!`.

## Installation

Use the documented installer scripts to install both `meshc` and `meshpkg`.

**macOS and Linux** (x86_64 or arm64, GNU libc on Linux)

```bash
curl -sSf https://meshlang.dev/install.sh | sh
```

**Windows** (x86_64, PowerShell)

```powershell
irm https://meshlang.dev/install.ps1 | iex
```

The installers put executables in `~/.mesh/bin` and runtime libraries in
`~/.mesh/lib`. On Windows, both directories are under `%USERPROFILE%\.mesh`.

### Verify the install

Both commands should print a version number.

```bash
meshc --version
meshpkg --version
```

### Read the guide and set up your coding tools

Run `meshc guide` to browse the offline guide, or open a topic with
`meshc guide syntax` or `meshc guide testing`. If your compiler doesn't
recognize `guide`, [build from source](#alternative-build-from-source).

To install the Mesh skill later, run `meshc skills setup`, choose your tools
and account or project scope, then confirm the directories.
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
- Configure [cluster routing and capacity](/docs/autonomous-clusters/) or run the [Docker/PostgreSQL release proof](/docs/distributed-proof/).
