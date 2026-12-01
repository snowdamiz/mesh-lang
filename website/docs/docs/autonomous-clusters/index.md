---
title: Autonomous Clusters
description: Configure Mesh-owned routing, admission, continuity, and capacity scaling
---

# Autonomous Clusters

The platform selects the ingress. Mesh chooses the worker, and the controller leader adjusts capacity through a driver. This requires no external autoscaler, execution load balancer, or Prometheus instance.

## What Mesh owns

- **Routing.** Mesh bounds admission and queues, maintains authenticated peer sessions, and uses load reports to place work.
- **Continuity.** Mesh tracks request, operation, attempt, and ownership identities. It replicates records and coordinates drain, ownership transfer, re-replication, and termination.
- **Capacity.** Each node adjusts its scheduler. Controllers commit desired worker counts through consensus. Operators can inspect decisions and audit events.

## PostgreSQL and SQLite have different jobs

Use PostgreSQL for shared application data, so gateways and workers see the same committed rows and can write concurrently. Mesh handles consensus, routing, scaling, and drain.

Each node has its own private SQLite continuity database for request hashes, attempts, ownership generations, replica state, retained responses, snapshot progress, and tombstones. Mesh replicates these records and synchronizes replacement nodes before they become Ready. Never share the SQLite file or use it in place of PostgreSQL.

## Manifest configuration

Autonomous policy belongs in `mesh.toml`:

```toml
[cluster]
mode = "autonomous"
default_replicas = 2
durability = "strict"

[cluster.controllers]
voters = 3
autoscale = false

[cluster.roles]
gateway = true
worker = true

[cluster.features]
protocol_two = true
durable_continuity = true
telemetry = true
local_scheduler_autoscaling = true
adaptive_routing = true
controller_quorum = true
horizontal_observe_only = false
automatic_scale_up = true
automatic_scale_down = true

[cluster.scheduler]
min_workers = 2
max_workers = 16
target_runnable_per_worker = 1.0
scale_up_window = "10s"
scale_down_window = "5m"

[cluster.autoscaling]
enabled = true
managed_roles = ["worker"]
min_nodes = 3
max_nodes = 20
target_inflight_per_node = 128
target_queue_wait = "25ms"
scale_up_window = "30s"
scale_down_window = "10m"
cooldown = "2m"
max_scale_up_step = 4
max_scale_down_step = 1
max_unavailable = 1

[cluster.routing]
algorithm = "adaptive"
load_report_interval = "500ms"
load_report_ttl = "2s"
max_inflight_per_node = 256
max_queued_per_node = 512
max_queued_bytes_per_node = "64MiB"
retry_budget_percent = 10

[cluster.continuity]
terminal_retention = "24h"
tombstone_retention = "48h"
max_terminal_records = 1000000
max_disk_bytes = "8GiB"
snapshot_chunk_bytes = "1MiB"

[cluster.capacity]
driver = "docker"
startup_timeout = "2m"
drain_timeout = "5m"
termination_timeout = "2m"
forced_termination = "never"

[cluster.capacity.docker]
image = "registry.example.com/todos@sha256:..."
pool = "workers"
template_revision = "2026-07-15"
network = "todos-private"
env = ["PORT=8080"]
```

Mesh rejects invalid bounds, even multi-voter quorums, missing driver templates, embedded provider secrets, infeasible replica counts, scale-down windows no longer than scale-up windows, and snapshot chunks above transport bounds. Docker `env` entries require `NAME=value`. Pass secrets by name with `MESH_CAPACITY_WORKER_ENV_ALLOWLIST` (see [Docker driver](/docs/capacity-drivers/#docker-driver)).

Controllers form a fixed, operator-administered voter set. Mesh rejects unsafe controller autoscaling; worker autoscaling never changes quorum membership.

For a staged rollout:

- `autoscaling.enabled = false` lets you enable transport, continuity, admission, local scheduling, and routing without provider credentials.
- Horizontal autoscaling requires protocol two, durable continuity, telemetry, and controller quorum.
- `horizontal_observe_only = true` evaluates and explains policy and observes the driver without committing policy-driven desired changes or creating, draining, or terminating capacity.
- `automatic_scale_up` and `automatic_scale_down` independently gate policy actions. Reconciliation still enforces an authenticated manual desired target.

## Handler and replica semantics

Replica counts include the owner:

```mesh
# Three copies: one owner executes, two other nodes retain the continuity record
@cluster(3)
pub fn recompute_accounts() -> Int do
  42
end

pub fn show_account(request :: Request) -> Response do
  case Request.param(request, "id") do
    Some(id) -> HTTP.response(200, json { id: id })
    None -> HTTP.response(400, json { error: "missing id" })
  end
end

fn main() do
  # Two copies of each request's record
  let router = HTTP.router()
    |> HTTP.on_get("/accounts/:id", HTTP.clustered(2, show_account))
  HTTP.serve(router, 8080)
end
```

An `@cluster` function takes no parameters. The runtime owns its continuity metadata. A clustered route receives the request. Omit the count to use `cluster.default_replicas`.

With strict durability, Mesh prepares the required record replicas before execution and rejects the request if it cannot reach the acknowledgement threshold.

## Request identity and safe replay

Every HTTP request has a globally unique correlation ID, which alone does not authorize replay. Require `Idempotency-Key` on mutating routes. Mesh scopes keys by application, stable handler identity, and authenticated tenant and stores a canonical request hash. The same request and key replay a retained success. Different request semantics under that key return a conflict.

After an indeterminate transport failure, Mesh starts replacement execution only for safe HTTP methods or requests with a validated caller idempotency key.

## Readiness and routing

Readiness requires identity, authentication, protocol negotiation, handler registration, continuity storage and synchronization, peer connectivity, admission, scheduler initialization, and application readiness.

For new work, adaptive routing excludes stale, overloaded, unready, draining, incompatible, and circuit-open workers. Deterministic power-of-two choices use capacity, pressure, reservations, locality, and failure penalties. The selected worker performs the authoritative reservation check before receiving the payload. Existing operations stay with their owner unless a newer fenced attempt transfers ownership.

## Scaling behavior

Each process adjusts scheduler workers within its local bounds. The controller quorum commits desired node counts. Only the current leader may invoke the [fenced capacity driver](/docs/capacity-drivers/).

Scale-up responds to sustained pressure in bounded steps. Scale-down requires a complete healthy telemetry window and freezes on missing reports, continuity risk, controller instability, driver failure, or incomplete drain.

Scale-down moves a node through Ready, Draining, Terminating, and Removed. Mesh excludes it from routing, completes or transfers work, and re-replicates continuity before termination.

The default `forced_termination = "never"` leaves an expired drain blocked for manual intervention. With `"after_drain_timeout"`, Mesh may abandon active work only when required continuity copies exist elsewhere and the draining membership generation is acknowledged. Mesh marks the owner lost under the existing fence, records the forced outcome and possible work loss, then terminates. It never force-terminates the only active copy or reports a clean drain. See [drain and cancellation](/docs/cluster-operations/#drain-and-cancellation).

## Application APIs

These APIs are read-only. Capacity changes require the authenticated operator channel.

```mesh
fn readiness(request) do
  let capacity = Cluster.capacity()
  let telemetry = Cluster.telemetry()
  HTTP.response(
    200,
    json {
      role: Cluster.role(),
      state: Cluster.state(),
      ready_nodes: Map.get(capacity, "ready_nodes"),
      runnable_actors: Map.get(telemetry, "runnable_actors")
    }
  )
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Cluster.capacity()` | `Map<String, Int>` | Local scheduler bounds and cluster node counts |
| `Cluster.pressure()` | `Map<String, String>` | Normalized pressure, dominant signal, and completeness |
| `Cluster.telemetry()` | `Map<String, Int>` | Fixed-name local runtime counters and gauges |
| `Cluster.role()` | `String` | Configured role string, such as `"gateway,worker"` |
| `Cluster.state()` | `String` | Current local lifecycle state |

### Capacity and Pressure Fields

`Cluster.capacity()` contains:

| Field | Meaning |
|-------|---------|
| `local_active_workers` | Scheduler workers currently active |
| `local_min_workers`, `local_max_workers` | Configured local elasticity bounds |
| `desired_nodes` | Consensus-committed desired capacity |
| `observed_nodes` | Capacity objects observed through the driver |
| `ready_nodes` | Nodes eligible to serve |
| `draining_nodes` | Nodes currently draining |

`Cluster.pressure()` returns normalized decimal `score`, `dominant_signal` (signal name), and `telemetry_complete` (`"true"` or `"false"`) as strings to preserve the score's decimal representation.

### Telemetry Fields

`Cluster.telemetry()` exposes fixed `Int` fields:

| Group | Fields |
|-------|--------|
| Scheduler | `active_workers`, `configured_workers`, `runnable_actors`, `global_run_queue_depth`, `scheduler_busy_nanoseconds_total`, `scheduler_idle_nanoseconds_total` |
| Mailboxes | `mailbox_messages`, `mailbox_depth_p50`, `mailbox_depth_p95`, `mailbox_depth_max` |
| HTTP | `http_connections`, `http_inflight_requests`, `http_queued_requests`, `http_queued_bytes`, `http_rejected_requests_total`, `http_outstanding_reservations`, `http_queue_wait_p95_nanoseconds`, `http_service_p95_nanoseconds`, `http_end_to_end_p95_nanoseconds` |
| Remote dispatch | `remote_dispatch_queued_items`, `remote_dispatch_queued_bytes`, `remote_dispatch_timeouts_total`, `remote_dispatch_retries_total`, `remote_dispatch_circuit_rejections_total`, `remote_dispatch_queue_rejections_total`, `remote_dispatch_open_circuits` |
| Process | `process_resident_memory_bytes`, `cpu_available_parallelism` |

Durations are in nanoseconds. Resident memory is `0` when unavailable. These fields describe the local process. For versioned cluster-wide snapshots, see [Cluster Operations](/docs/cluster-operations/#start-with-read-only-state).

`mailbox_messages` counts every queued message. Depth fields summarize the latest 512 observations. Each mailbox samples its first successful enqueue, then about one in 16 at varying intervals. The sampled maximum can miss spikes, but capacity limits count every message.

### Request Identity Accessors

```mesh
fn create_order(request) do
  let request_id = HTTP.request_id(request)
  case HTTP.idempotency_key(request) do
    Some(key) -> HTTP.response(202, json { request_id: request_id, key: key })
    None -> HTTP.response(400, json { error: "Idempotency-Key is required" })
  end
end
```

`HTTP.request_id(request) -> String` always returns the runtime correlation ID. `HTTP.idempotency_key(request) -> Option<String>` returns a validated caller key when present.

## Advanced Continuity API

Use `HTTP.clustered` for HTTP continuity submission, reservation, completion, and replay. Custom admitted work can use the same record model through `Continuity`:

| Function | Returns | Description |
|----------|---------|-------------|
| `Continuity.submit(request_key, payload_hash, ingress, owner, replica, required_replicas, routed_remotely, fell_back_locally)` | `Result<ContinuitySubmitDecision, String>` | Submit explicitly placed work |
| `Continuity.submit_declared_work(runtime_name, request_key, payload_hash, replica_hint)` | `Result<ContinuitySubmitDecision, String>` | Submit work for an `@cluster` declaration |
| `Continuity.status(request_key)` | `Result<ContinuityRecord, String>` | Read the current record |
| `Continuity.authority_status()` | `Result<ContinuityAuthorityStatus, String>` | Read role, promotion epoch, and replication health |
| `Continuity.mark_completed(request_key, attempt_id, execution_node)` | `Result<ContinuityRecord, String>` | Complete the current fenced attempt |
| `Continuity.acknowledge_replica(request_key, attempt_id)` | `Result<ContinuityRecord, String>` | Acknowledge replica preparation |

The registered `@cluster` policy sets the declared replica count. For API compatibility, `replica_hint` must be non-negative but cannot override that count.

Request keys, payload hashes, and node names have a 4096-byte limit each. Mesh rejects longer values with `continuity_text_too_large`. A rejected record's `error`, even from a remote node, retains at most the first 4096 bytes of the reason, cut at a character boundary.

`ContinuitySubmitDecision` contains:

| Field | Values or meaning |
|-------|-------------------|
| `outcome` | `"created"`, `"duplicate"`, `"conflict"`, or `"rejected"` |
| `conflict_reason` | Empty unless submission conflicted |
| `record` | The current `ContinuityRecord` |

`ContinuityRecord` fields:

| Group | Fields |
|-------|--------|
| Identity and fence | `request_key`, `payload_hash`, `attempt_id` |
| Progress | `phase`, `result`, `error` |
| Placement | `ingress_node`, `owner_node`, `replica_node`, `execution_node` |
| Replication | `replication_count`, `replica_status`, `replication_health` |
| Authority | `cluster_role`, `promotion_epoch` |
| Routing | `routed_remotely`, `fell_back_locally` |

`phase` is `"submitted"`, `"completed"`, or `"rejected"`; `result` is `"pending"`, `"succeeded"`, or `"rejected"`. Treat `attempt_id` and the ownership fields as fences: never complete a different or older attempt.

## Operational safety

- Losing controller quorum freezes scaling and destructive operations while ready data-plane nodes continue bounded service.
- Missing load reports make a worker routing-ineligible and prevent scale-down.
- Saturation returns an explicit temporary failure without consuming the reserved control budget.
- A late draining node cannot resume an old attempt because ownership generations are fenced.
- Autonomous protocol features require mutually authenticated protocol-two sessions. Protocol-one peers remain a manual-mode compatibility path.

## Next steps

- [Cluster Operations](/docs/cluster-operations/)
- [Capacity Drivers](/docs/capacity-drivers/)
- [Cluster Migration](/docs/cluster-migration/)
- [Distributed Proof](/docs/distributed-proof/)
