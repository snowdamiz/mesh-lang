# Mesh clustering

## Application bootstrap and starters

`meshc init --clustered <name>` generates a route-free project. It puts the declaration in `work.mpl` and calls `Node.start_from_env()` once in `main.mpl`. The runtime derives the handler name from the module and function, such as `Work.add`. The runtime submits declared startup work automatically and records completion when the handler returns. Standby nodes skip startup submission. [Clustered scaffold and two-node walkthrough](https://meshlang.dev/docs/getting-started/clustered-example/)

```mesh
# work.mpl
@cluster pub fn add() -> Int do
	1 + 1
end
```

```mesh
# main.mpl
fn main() do
	case Node.start_from_env() do
		Ok(status) -> println("mode=#{status.mode} node=#{status.node_name}")
		Err(reason) -> println("bootstrap failed: #{reason}")
	end
end
```

`Node.start_from_env()` returns `Result<BootstrapStatus, String>`. The status has `mode`, `node_name`, `cluster_port`, and `discovery_seed` fields. With no cluster hints or cookie, startup selects standalone mode. Clustered startup reads `MESH_CLUSTER_COOKIE`, `MESH_DISCOVERY_SEED`, `MESH_NODE_NAME`, `MESH_NODE_HOST`, `MESH_CLUSTER_PORT` (default `4370`), `MESH_CONTINUITY_ROLE` (`primary` or `standby`), and `MESH_CONTINUITY_PROMOTION_EPOCH`. Setting any cluster hint (`MESH_DISCOVERY_SEED`, `MESH_NODE_NAME`, or `MESH_NODE_HOST`) without `MESH_CLUSTER_COOKIE`, or setting `MESH_CLUSTER_COOKIE` without `MESH_DISCOVERY_SEED`, fails closed with `Err` (a valid `MESH_CLUSTER_PORT` alone still runs standalone). Autonomous mode requires a cookie of at least 32 bytes plus `MESH_CLUSTER_MODE=autonomous`, `MESH_CLUSTER_ID`, `MESH_STABLE_NODE_ID`, `MESH_CONTROLLER_VOTERS`, TLS DER env vars, and `MESH_OPERATOR_KEY`. [Bootstrap fields](https://meshlang.dev/docs/distributed/#recommended-environment-bootstrap) · [Bootstrap environment](https://meshlang.dev/docs/environment-variables/#node-bootstrap)

A declaration is a public zero-argument function. `@cluster(N)` takes a positive literal replica count (1 through 32) including the executing owner. An omitted count uses `[cluster].default_replicas` (also capped at 32) or the runtime default of 2. [Cluster declarations](https://meshlang.dev/docs/reference/#cluster-declarations) · [Handler and replica semantics](https://meshlang.dev/docs/autonomous-clusters/#handler-and-replica-semantics)

| Starter | What it includes |
| --- | --- |
| `meshc init --clustered <name>` | Source-declared startup work and runtime bootstrap. |
| `meshc init --template todo-api --db postgres <name>` | Shared PostgreSQL storage, `work.mpl` declaring `Work.sync_todos`, and a mix of clustered and local HTTP routes. See `examples/todo-postgres` in the checkout. |
| `meshc init --template todo-api --db sqlite <name>` | Single-node HTTP, local SQLite, and actor-backed write rate limiting. See `examples/todo-sqlite` in the checkout. |

## Distributed actors and names

- `Node.start(name, cookie)` and `Node.connect(name)` are manual startup and connection operations for explicitly managed protocol-one clusters. Names use `name@host:port`. `Node.start` returns `0` ok, `-1` already started, `-2` bind failed, or `-3` invalid name/cookie/TLS. `Node.connect` returns `0` ok, `-1` not started, `-2` TCP connect failed, or `-3` handshake/format failed. Protocol one uses TLS and cookie authentication. Autonomous protocol two requires mutual TLS and signed cluster-scoped identities. `Node.self()` returns the local name (`""` before startup) and `Node.list()` returns authenticated peers (`[]` before startup). [Manual startup, connections, and status codes](https://meshlang.dev/docs/distributed/#manual-node-startup)
- `Node.spawn(node, actor, args...)` and `Node.spawn_link(node, actor, args...)` start a named actor on a peer and return its typed PID, or PID `0` on failure. The linked form propagates abnormal exits. Spawn arguments accept only `Int`, `Float`, `Bool`, `String`, `Pid`, and `()`; composite values (structs, lists, maps, sums, tuples) are rejected at compile time. Remote messages copy transferable values and can carry a reply PID; functions, resources, `Plaintext<T>`, and local runtime handles cannot cross the connection. [Remote spawn and messaging](https://meshlang.dev/docs/distributed/#remote-actors)
- `Process.register` and `Process.whereis` are local. `Global.register` and `Global.unregister` use a replicated name registry and return `0` on success or `1` on empty, duplicate, or absent names. `Global.whereis` returns an untyped `Pid` (`0` when absent). Lookups are local, and the runtime cleans up names on process exit or node disconnect. [Global registry](https://meshlang.dev/docs/distributed/#global-registry)
- `Node.monitor(name, message)` must be called inside an `actor` block. It sends the calling actor a typed message once when the peer disconnects, or immediately if already disconnected. It returns a `0`/`1` status code (`1` before node startup), not a monitor reference, so do not pass it to `Process.demonitor`. `Process.monitor(pid, message)` also works for remote PIDs and fires on process exit or node loss. [Node monitoring](https://meshlang.dev/docs/distributed/#node-monitoring)

## Clustered routes and continuity

`HTTP.clustered(handler)` and `HTTP.clustered(N, handler)` wrap a named public function in route-handler position. Mesh selects one executor and retains request continuity records. A count of 1 has the owner record only. A count of 2 requests an owner and one replica. The PostgreSQL Todo example wraps its read routes with count 1 and its idempotent create route and pressure probe with count 2. Health, toggle, and delete routes are local. The SQLite starter uses local routes throughout. [Clustered route contract](http.md#clustered-routes)

Strict durability requires replica preparation before execution. A request ID correlates traffic. A validated caller `Idempotency-Key` (1 to 255 printable ASCII bytes without whitespace) allows replay for a matching request, scoped by application, handler, and tenant. Reusing a key with different request semantics conflicts. Following indeterminate delivery, automatic replacement execution requires a safe HTTP method (`GET`, `HEAD`, `OPTIONS`, or `TRACE`) or a validated caller key. [Request identity and replay](https://meshlang.dev/docs/autonomous-clusters/#request-identity-and-safe-replay)

`Continuity.submit_declared_work(runtime_name, request_key, payload_hash, required_replica_count)` submits custom work for a registered `@cluster` function (it rejects negative counts and overrides the count with the declared handler's policy). `Continuity.status` reads a record and `Continuity.authority_status` reports role, promotion epoch, and replication health. Advanced callers can use `Continuity.submit(request_key, payload_hash, ingress_node, owner_node, replica_node, required_replica_count, routed_remotely, fell_back_locally)` for explicitly placed work (where `required_replica_count` excludes the owner, so total copies equal `required_replica_count + 1`, opposite to `@cluster(N)`), `Continuity.acknowledge_replica` to report replica preparation, or `Continuity.mark_completed` to complete the current attempt. Use the returned attempt ID and execution owner when completing work. `Continuity.promote` is disabled at compile time. [Continuity functions and record fields](https://meshlang.dev/docs/autonomous-clusters/#advanced-continuity-api)

## Configuration, inspection, and operation

The `[cluster]` manifest configures `mode`, `default_replicas`, `durability`, `controllers`, `roles`, `features`, `scheduler`, `autoscaling`, `routing` (including admission limits `max_inflight_per_node`, `max_queued_per_node`, `max_queued_bytes_per_node`), `continuity`, and `capacity`. Unknown fields and legacy `enabled`/`declarations` keys fail closed. Mesh keeps per-node continuity state and replicates it across nodes. Use PostgreSQL for shared application state. Capacity changes pass through the authenticated operator and fenced capacity-driver interfaces. [Manifest configuration](https://meshlang.dev/docs/autonomous-clusters/#manifest-configuration) · [Capacity drivers](https://meshlang.dev/docs/capacity-drivers/)

Application code reads local runtime state through `Cluster.capacity() -> Map<String, Int>` (`local_active_workers`, `local_min_workers`, `local_max_workers`, `desired_nodes`, `observed_nodes`, `ready_nodes`, `draining_nodes`), `Cluster.pressure() -> Map<String, String>` (`score`, `dominant_signal`, `telemetry_complete`), `Cluster.telemetry() -> Map<String, Int>`, `Cluster.role() -> String` (default `"gateway,worker"`), and `Cluster.state() -> String`. [Application APIs and fields](https://meshlang.dev/docs/autonomous-clusters/#application-apis)

Use the runtime CLI to inspect a node. List continuity records first to discover request keys.

```bash
meshc cluster status <name@host:port> --json
meshc cluster continuity <name@host:port> --json
meshc cluster continuity <name@host:port> <request-key> --json
meshc cluster diagnostics <name@host:port> --json
```

Additional `meshc cluster` read subcommands are `snapshot`, `capacity`, `pressure`, `routing`, `scaling`, `events`, and `explain <target> <request-key>`. Authenticated control subcommands are `autoscale pause`, `autoscale resume`, `scale <target> <worker_nodes>`, `drain <target> <node_id>`, and `cancel-drain <target> <node_id>`. `meshc proof` provides four release proof suites: `docker-autoscaling`, `continuity-soak`, `autonomous-performance`, and `autonomous-chaos`. [Cluster operations](https://meshlang.dev/docs/cluster-operations/) · [Distributed proof and prerequisites](https://meshlang.dev/docs/distributed-proof/) · [Proof commands](https://meshlang.dev/docs/tooling/#proof-commands) · [Cluster migration](https://meshlang.dev/docs/cluster-migration/)
