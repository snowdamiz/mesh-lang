---
title: Clustered Example
description: Run two local Mesh nodes and inspect clustered work from the CLI.
---

# Clustered Example

Run a primary and a standby on your machine, then inspect the work they track.

## Generate the scaffold

```bash
meshc init --clustered hello_cluster
cd hello_cluster
```

The project contains `mesh.toml`, `main.mpl`, `work.mpl`, and a `README.md` with startup instructions.

## Clustered work {#what-the-scaffold-proves}

Mesh starts `Work.add` and tracks its completion without HTTP routes, a submit handler, or a work-delay setting.

## Generated files {#understand-the-generated-files}

### `mesh.toml`

The manifest needs only package metadata and dependencies.

```toml
[package]
name = "hello_cluster"
version = "0.1.0"

[dependencies]
```

Declare clustered work in `work.mpl`. This example needs no `[cluster]` settings.

### `main.mpl`

Start the node from its environment and log the result.

```mesh
fn main() do
  case Node.start_from_env() do
    Ok(status) -> log_bootstrap(status)
    Err(reason) -> log_bootstrap_failure(reason)
  end
end
```

### `work.mpl`

Mark the function with `@cluster`.

```mesh
@cluster pub fn add() -> Int do
  1 + 1
end
```

The runtime names the handler `Work.add` after its module and function. When it returns `2`, the runtime closes its continuity record.

## Build the example

```bash
meshc build .
```

This creates `./output`. To name the executable, pass `--output hello_cluster`.

## Run two local nodes

In separate terminals, start both nodes with the same cookie and discovery seed.

### Terminal 1 — primary

```bash
MESH_CLUSTER_COOKIE=dev-cookie \
MESH_NODE_NAME=primary@127.0.0.1:4370 \
MESH_DISCOVERY_SEED=localhost \
MESH_CLUSTER_PORT=4370 \
MESH_CONTINUITY_ROLE=primary \
MESH_CONTINUITY_PROMOTION_EPOCH=0 \
./output
```

### Terminal 2 — standby

```bash
MESH_CLUSTER_COOKIE=dev-cookie \
MESH_NODE_NAME='standby@[::1]:4370' \
MESH_DISCOVERY_SEED=localhost \
MESH_CLUSTER_PORT=4370 \
MESH_CONTINUITY_ROLE=standby \
MESH_CONTINUITY_PROMOTION_EPOCH=0 \
./output
```

Each terminal should log its node name, cluster port, and discovery seed.

## Inspect the cluster {#inspect-cluster-truth-with-the-runtime-cli}

### 1. Status

```bash
meshc cluster status primary@127.0.0.1:4370 --json
meshc cluster status 'standby@[::1]:4370' --json
```

Check that both nodes appear. Compare `cluster_role`, `promotion_epoch`, and `replication_health`.

### 2. Continuity list

```bash
meshc cluster continuity primary@127.0.0.1:4370 --json
meshc cluster continuity 'standby@[::1]:4370' --json
```

Find the startup record and copy its request key.

### 3. Continuity record

Replace `<request-key>` with the key you copied.

```bash
meshc cluster continuity primary@127.0.0.1:4370 <request-key> --json
meshc cluster continuity 'standby@[::1]:4370' <request-key> --json
```

### 4. Diagnostics

```bash
meshc cluster diagnostics primary@127.0.0.1:4370 --json
```

Use diagnostics for the broader cluster state.

## Starter projects {#after-the-scaffold-pick-the-follow-on-starter}

- For a single-node API, run `meshc init --template todo-api --db sqlite my_local_todo`. It includes package tests and local `/health`. See the [SQLite Todo example](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-sqlite/README.md).
- For shared storage, run `meshc init --template todo-api --db postgres my_shared_todo`. Reads and idempotent `POST /todos` can run across nodes. Health checks and keyless updates and deletes stay local. The [PostgreSQL Todo example](https://github.com/hyperpush-org/mesh-lang/blob/main/examples/todo-postgres/README.md) adds the pressure route and two replicas used in the release proof.
- For production routing and capacity, see [Autonomous Clusters](/docs/autonomous-clusters/).

## Release proof {#need-the-release-proof}

Run the [Docker/PostgreSQL autoscaling proof](/docs/distributed-proof/). The [proof command reference](/docs/tooling/#proof-commands) covers chaos, performance, and continuity-soak tests.

## What to read next

[Getting Started](/docs/getting-started/) · [Developer Tools](/docs/tooling/) · [Distributed Actors](/docs/distributed/)
