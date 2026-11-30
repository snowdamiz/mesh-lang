---
title: Distributed Proof
description: Run the PostgreSQL-backed Docker proof for autonomous scaling, routing, failover, and drain
prev: false
next: false
---

# Distributed Proof

Run the autonomous clustering release proof from the repository:

```bash
cargo run -p meshc -- proof docker-autoscaling
```

With an installed compiler, run `meshc proof docker-autoscaling`.

The local proof exercises Mesh's telemetry-driven Docker scaling, live routing, failover, drain, and PostgreSQL integrity. See [Autonomous Clusters](/docs/autonomous-clusters/) for configuration and [Cluster Operations](/docs/cluster-operations/) for operator commands.

## Prerequisites

- Docker Engine and Docker Compose v2
- OpenSSL
- a supported Linux host or Docker Desktop environment
- enough memory and CPU for three controllers, two gateways, PostgreSQL, two baseline workers, four proof-support containers, and up to five Ready workers
- local access to build the Mesh application and driver images

The first run may pull pinned base images. The proof needs no cloud account, Kubernetes, Prometheus, external load balancer, or hosted control plane.

## Topology

The fixed topology includes three controller voters, two gateway-only processes, PostgreSQL, two baseline workers, a dedicated mTLS Docker driver service, a load generator, and an evidence collector. The driver adds worker-only containers on the proof network.

Only the driver can access Docker Engine. Workers receive no Docker credentials. For production, follow [Docker driver security](/docs/capacity-drivers/#docker-driver) rather than copying the proof's host-root-equivalent socket access.

## What PostgreSQL proves

The proof seeds acknowledged Todo mutations in shared PostgreSQL and verifies the row count after all routing, failover, and scaling phases. SQLite stores per-node continuity instead. See [database roles](/docs/autonomous-clusters/#postgresql-and-sqlite-have-different-jobs).

PostgreSQL readiness requires continuous availability across the entrypoint's temporary initialization server and final server restart. A connection during initialization alone cannot pass.

## Proof sequence

1. Records Docker, Compose, source, and dirty-worktree information, generates temporary node and driver mTLS identities, validates the resolved Compose configuration with secrets redacted, and reproducibly builds both images.
2. Starts a uniquely named project, waits for PostgreSQL, quorum, gateways, baseline worker readiness, continuity synchronization, and application readiness, then records baseline capacity and labels.
3. Sends sustained traffic through both gateways, checks request-key uniqueness, and observes a policy-driven desired increase and Docker `EnsureNode` operations.
4. Follows the latest committed desired revision. Waits for desired, observed, Ready, and provider worker counts to converge and stay converged before benchmarking.
5. Completes 1,000 synchronized remote requests with unique continuity keys, zero failures, and p99 at or below 6,000 ms.
6. Abruptly kills a worker and verifies replacement at the committed desired count. Kills the controller leader and verifies a higher-term leader without duplicate capacity.
7. Removes load and waits for a complete healthy scale-down window. Observes Draining, routing exclusion, continuity transfer and re-replication, termination, and provider-observed absence.
8. Verifies return to minimum capacity without oscillation, then checks operation IDs, labels, routing, error bounds, continuity, PostgreSQL state, and cleanup.

Mesh initiates both scaling directions. The proof never changes desired capacity manually or uses `docker compose scale`.

## Evidence

The command prints the evidence directory. Open `summary.json` for the 36 release assertions and final verdict. Use the timestamped bundle to investigate individual failures.

- Environment and image IDs, redacted Compose configuration and logs, and managed-worker logs with secrets redacted.
- Capacity at baseline, peak, drain, and completion, plus controller consensus, ordered driver decisions and operations, and container lifecycle and labels.
- Routing counts by gateway and worker, results for 1,000 requests and injected failures, continuity samples, database integrity, and cleanup results.

On success or failure, the proof collects evidence before cleanup. By default, it removes the project, driver-created workers, networks, temporary volumes, and temporary credentials.

## Debugging options

```bash
# Keep the failed or successful topology for live inspection
cargo run -p meshc -- proof docker-autoscaling --keep-running

# Reuse local proof images
cargo run -p meshc -- proof docker-autoscaling --no-build

# Choose the evidence location
cargo run -p meshc -- proof docker-autoscaling --evidence-dir ./proof-evidence
```

Use `--keep-running` if the evidence bundle doesn't explain the failure.

## Pass criteria

The proof exits nonzero unless all [checks in the proof sequence](#proof-sequence) pass. Operation IDs must stay unique, both gateways must serve traffic, only Ready eligible workers may execute new work, draining nodes receive none, admitted safe work retains continuity, and PostgreSQL matches acknowledged mutations. The proof must enforce all resource bounds and complete cleanup.

This command is mandatory for autonomous clustering releases. A mocked driver, manual replica change, hosted-only demonstration, or CI-only result cannot replace it.
