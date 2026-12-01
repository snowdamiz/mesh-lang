---
title: Cluster Operations
description: Inspect and operate an autonomous Mesh cluster safely
---

# Cluster Operations

Use a mutually authenticated operator identity and the target controller address. Runtime JSON schema 6 retains schema-5 read compatibility and adds bounded telemetry for the local scheduler, mailboxes, HTTP latency, remote dispatch, process resources, capacity driver, peer send buffers, and continuity store. Reject unsupported schema versions in automation.

## Start with read-only state

```bash
meshc cluster status controller@10.0.0.10:4370 --json
meshc cluster capacity controller@10.0.0.10:4370 --json
meshc cluster pressure controller@10.0.0.10:4370 --json
meshc cluster routing controller@10.0.0.10:4370 --json
meshc cluster scaling controller@10.0.0.10:4370 --json
meshc cluster events controller@10.0.0.10:4370 --json
```

Compare desired, observed, Ready, and draining counts. Driver acceptance proves neither existence nor readiness. Even a healthy process may be routing-ineligible. If a provider reports Ready but the object never joins authenticated Mesh membership, Mesh waits the configured join/drain grace, fences it, removes it without a continuity drain, and replaces it. It could not have owned admitted work.

The scaling snapshot includes `observe_only`, `automatic_scale_up`, and `automatic_scale_down`. Observe-only recommends changes but commits no desired changes or provider mutations. To identify peers blocking protocol-two activation, inspect `protocol_version`, `protocol_capabilities`, `autonomous_protocol_enabled`, and `protocol_disabled_reason`.

Investigate a request key with `cluster explain` for placement or rejection and `cluster continuity` for attempt, owner, replicas, durability, response retention, and terminal state.

## Pause before uncertain intervention

```bash
meshc cluster autoscale pause controller@10.0.0.10:4370 \
  --reason "investigating provider errors"
```

Pause prevents new automatic desired-capacity changes. It neither stops traffic nor cancels active termination nor changes the desired count. Confirm the committed pause in `cluster scaling` and `cluster events`.

Resume only with complete telemetry, stable quorum, and driver observation by cluster and operation labels:

```bash
meshc cluster autoscale resume controller@10.0.0.10:4370 \
  --reason "provider observation restored"
```

## Manual desired capacity

Manual overrides use the same authenticated, fenced control log as automatic decisions:

```bash
meshc cluster scale controller@10.0.0.10:4370 6 \
  --reason "planned event capacity"
```

Keep the count within policy bounds. Check provider state and Mesh readiness separately. Do not invent a new operation ID on retry. The reconciler re-observes the committed desired revision.

## Drain and cancellation

```bash
meshc cluster drain controller@10.0.0.10:4370 <node-id> \
  --reason "host maintenance"
```

Before termination, confirm all drain gates. The node must be Draining and routing-ineligible, active work must decrease or transfer, required replicas must exist elsewhere, and no unique capability or voter responsibility can remain.

Cancel the drain before termination if load rebounds or maintenance is called off:

```bash
meshc cluster cancel-drain controller@10.0.0.10:4370 <node-id> \
  --reason "load rebound"
```

Once termination begins, provision a replacement; do not try to revive the node.

When `drain_timeout` expires, the default `forced_termination = "never"` leaves the node Draining with `drain_timeout_manual_intervention_required`. Inspect work and replicas before acting. With `after_drain_timeout`, Mesh may abandon active work only under the [forced termination conditions](/docs/autonomous-clusters/#scaling-behavior). The event `forced_termination_after_drain_timeout` means a forced outcome, never graceful completion.

## Failure triage

### Worker loss

Verify that Mesh excludes the worker when its load report expires, fences ownership, recovers only safe work, and reconciles desired capacity. Inspect continuity errors before removing another node.

### Controller leader loss

Expect the remaining majority to elect a higher-term leader. Compare the committed desired revision and driver operation IDs across the election. Each ID must identify at most one capacity object.

### Controller quorum loss

Scaling and destructive calls must freeze. Serve through Ready nodes, restore a majority, and avoid provider mutations Mesh cannot reconcile by labels.

### Missing telemetry

Stale workers become routing-ineligible. Missing telemetry must freeze scale-down. Treat missing reports as unknown, not zero. Check peer connectivity, protocol capability, load-report sequence, and control-queue health.

### Driver timeout or partial success

Before retrying, [observe provider objects by label](/docs/capacity-drivers/#docker-driver). Adopt one exact match. Quarantine mismatched orphans. Absence during deletion is success.

### Continuity pressure

Never remove the only live copy of active state. Inspect pending records, replica acknowledgements, synchronization lag, disk limit, and compaction lag. Restore a replica or cancel the drain.

### PostgreSQL outage

Database-backed routes should fail readiness or return an application failure. Mesh control and continuity remain independent. Restore PostgreSQL and verify migrations before restoring application readiness.

## Audit and secret handling

Controls log bounded actor, action, reason, and sequence diagnostics, including rejections. Destructive actions also record term, desired revision, operation ID, and outcome. Rejections never retain signatures. Keep cookies, TLS private keys, provider tokens, database URLs, request bodies, and idempotency keys out of logs and events. See [Docker driver security](/docs/capacity-drivers/#docker-driver) for socket authority.

## Credential lifecycle and rolling rotation

Overlapping trust keyrings allow credential rotation without restarting the whole cluster at once. List values separated by commas. Senders sign with the first key; receivers accept any listed key.

| Credential | Configuration | Rotation behavior |
| --- | --- | --- |
| Node TLS roots | `MESH_TLS_CA_DER_B64` | One or more base64 DER roots; the local certificate and private key remain single-valued |
| Signed node claims | `MESH_NODE_IDENTITY_VERIFY_KEYS_B64` | One or more Ed25519 public keys; claims bind cluster, stable node ID, advertised name, roles, and expiry |
| Cluster-cookie compatibility HMAC | `MESH_CLUSTER_COOKIE` | In autonomous mode every generation must be at least 32 characters; other clusters need only a non-empty cookie. First key signs the handshake; every listed key verifies. |
| Operator control HMAC | `MESH_OPERATOR_KEY` or owner-only `--operator-key-file PATH` | Every retained key must be at least 32 characters. The CLI signs with its first key; controllers verify every configured key. Literal secret argv flags are intentionally unsupported. |
| Driver TLS roots | `MESH_DOCKER_DRIVER_CA_DER_B64` | One or more base64 DER roots for both client and service verification |
| Driver request HMAC | `MESH_DOCKER_DRIVER_SHARED_KEY` | Each side signs with its first key and verifies every listed key |

Use this order:

1. Add the new CA or verification/HMAC key after the old key on every verifier and roll nodes while old credentials still sign.
2. Confirm all voters, gateways, workers, operators, and the driver trust both generations.
3. Put the new key first and issue new certificates or signed identity envelopes; roll one non-voter at a time, then one controller voter at a time while preserving a majority.
4. Confirm protocol-two sessions, quorum, operator controls, and driver observation across mixed generations.
5. Remove the old key and roll again. Revoke it or its issuer only when no retained process uses it.

Pause autoscaling before rotating controller or driver authority. Changing signers before verifiers causes peers to reject the new credentials. Identity claims cannot exceed 31 days. Replace them before expiry.

## Evidence to retain

Retain versioned status snapshots, controller terms, desired revisions, decisions, driver operations, provider labels, routing counts, continuity samples, redacted logs, and database integrity results. Record wall-clock time for correlation. Use monotonic deadlines for automated decisions.
