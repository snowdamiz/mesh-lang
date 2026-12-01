---
title: Cluster Migration
description: Move from manual or primary/standby Mesh deployment to autonomous protocol two
---

# Cluster Migration

Keep capacity fixed until the first eight [migration steps](#migration-sequence) pass.

## Compatibility matrix

| Cluster state | Protocol one peers | Protocol two peers | Autonomous scaling | Adaptive routing |
| --- | --- | --- | --- | --- |
| Manual protocol one | Supported | Supported | Off | Optional static fallback |
| Mixed version | Supported for data peers | Supported | Off | Off until every eligible peer advertises required capabilities |
| Autonomous | Controllers rejected if incompatible | Required | Available with quorum | Available for Ready compatible workers |

## Protocol capability timeline

| Release stage | Read compatibility | Write behavior | Rollback boundary |
| --- | --- | --- | --- |
| Protocol-one manual | Protocol one data frames | Protocol one only | Existing manual binaries |
| Transition | Protocol one and protocol two data frames | New identities and continuity are written only after capability negotiation | Fixed capacity, protocol-one placement; retain version-two state |
| Autonomous candidate | Protocol two plus retained protocol-one data decoder | Autonomous control stays disabled until every voter and eligible worker has the required capabilities | Pause automation and use fixed desired capacity |
| Autonomous current | Protocol two required for controllers, drivers, and autonomous workers | Fenced consensus, durable continuity, adaptive routing, and driver operations | Static/manual placement with protocol-two transport and durable state |

The protocol-one decoder supports migration, not autonomous security. Its removal requires fleet telemetry showing no remaining protocol-one peers and a separate [compatibility release](/docs/autonomous-release-notes/#capability-and-compatibility-timeline).

Peers negotiate version, frame bounds, roles, and capabilities. Older peers cannot silently interpret new control frames. Inspect the per-peer [protocol status fields](/docs/cluster-operations/#start-with-read-only-state) introduced in runtime JSON schema 5. Treat unknown schemas as incompatible.

## Migration sequence

1. Upgrade binaries while keeping manual placement and fixed scheduler capacity.
2. Configure stable node, boot, cluster, and application identities plus mutually authenticated TLS.
3. Enable protocol-two sessions and verify persistent multiplexed traffic, queue bounds, and operator queries.
4. Enable each node's private durable continuity store and verify restart hydration, snapshot resume, retention, and tombstones.
5. Enable admission and telemetry with local scheduler minimum equal to maximum.
6. Run adaptive routing in observation mode, then enable it first for safe reads.
7. Bootstrap an explicit odd controller voter set and verify majority commit and leader failover.
8. Configure the capacity driver in observe-only mode and reconcile all existing objects by labels.
9. Enable bounded scale-up while automatic scale-down remains disabled.
10. Run the Docker release proof and a production-driver staging proof.
11. Enable one-node-at-a-time scale-down and verify drain, transfer, re-replication, termination, and observed absence.

Before passing step 3, test the mixed-version path. Roll from version one to two one node at a time. Confirm autonomous control stays disabled until every voter and eligible worker advertises the required protocol-two capabilities. Roll back to one at fixed capacity, retaining version-two continuity and consensus state. A protocol-two-only test does not satisfy this gate.

## Source and manifest changes

Put policy in the `[cluster]` manifest sections. Keep replica counts in source with `@cluster(N)` and `HTTP.clustered(N, handler)`. See [replica semantics](/docs/autonomous-clusters/#handler-and-replica-semantics).

Keep `Node.start` and `Node.start_from_env` applications in manual mode until the manifest is ready. Environment settings remain migration aliases. The validated embedded manifest takes precedence in autonomous mode.

## Primary/standby migration

A primary/standby promotion epoch is not controller consensus. At fixed capacity, introduce the quorum, synchronize node-local continuity stores, and verify fenced ownership generations before multiple active ingresses place work.

## Rollback

Pause the autoscaler, set a safe fixed desired count, disable automatic scale-down, and switch to static/manual placement. Keep protocol-two transport and durable continuity. Revoking provider credentials stops new mutations but does not replace a committed pause. Retain version-two continuity and control state and export it before a binary downgrade.

Restore quorum before provider changes. If the driver is unhealthy, reconcile objects by labels before resuming. If capability checks fail, keep capacity fixed until every voter and eligible worker is compatible.

Autonomous cluster-cookie generations and operator HMAC keys need at least 32 characters each. Follow [credential rotation](/docs/cluster-operations/#credential-lifecycle-and-rolling-rotation). Never combine a binary rollback with signer-first rotation.
