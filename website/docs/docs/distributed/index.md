---
title: Distributed Actors
description: Environment bootstrap, node connections, remote actors, monitoring, and local and global process registries in Mesh
---

# Distributed Actors

For manifest-driven routing, admission, continuity, and scaling, see [Autonomous Clusters](/docs/autonomous-clusters/). Use [Cluster Operations](/docs/cluster-operations/) for operator controls and [Distributed Proof](/docs/distributed-proof/) for the required Docker and PostgreSQL release gate.

After nodes authenticate and connect, remote PIDs use the same typed `send` and `receive` as local actors.

Choose a startup path:

- `Node.start_from_env()`: Recommended application bootstrap. Selects standalone or clustered mode and starts autonomous runtime components when configured.
- `Node.start(name, cookie)` and `Node.connect(name)`: Manual primitives for local experiments and explicitly managed protocol-one clusters.

Protocol-one connections use TLS and an HMAC-SHA256 cookie challenge. Autonomous protocol-two peers also require mutual TLS and a signed, cluster-scoped node identity. A cookie alone is insufficient.

## Recommended Environment Bootstrap

Call `Node.start_from_env` once at application startup:

```mesh
fn main() do
  case Node.start_from_env() do
    Ok(status) ->
      println(
        "mode=#{status.mode} node=#{status.node_name} port=#{status.cluster_port}"
      )
    Err(error) -> println("runtime bootstrap failed: #{error}")
  end
end
```

`BootstrapStatus` exposes:

| Field | Description |
|-------|-------------|
| `mode` | `"standalone"` or `"cluster"` |
| `node_name` | Advertised node name, empty in standalone mode |
| `cluster_port` | Bound/discovered cluster port; the default is `4370` |
| `discovery_seed` | Configured discovery seed, empty in standalone mode |

When both cluster hints and `MESH_CLUSTER_COOKIE` are absent, bootstrap succeeds in standalone mode. Cluster mode reads [node bootstrap environment variables](/docs/environment-variables/#node-bootstrap): `MESH_NODE_NAME`, `MESH_NODE_HOST`, `MESH_CLUSTER_PORT`, `MESH_CLUSTER_COOKIE`, and `MESH_DISCOVERY_SEED`. Supported platform metadata can supply the node identity. Manifest-driven builds embed validated controller, routing, continuity, and capacity policy.

## Manual Node Startup

`Node.start` starts a named node with a TCP listener for peer connections:

```mesh
fn main() do
  let status = Node.start("app@localhost:4000", "a-development-cookie")
  if status == 0 do
    println("node started")
  else
    println("node start failed: #{status}")
  end
end
```

Pass a name in `"name@host:port"` format and the shared secret cookie. The runtime configures the protocol transport and accepts peer connections. Return codes:

| Code | Meaning |
| --- | --- |
| 0 | Started |
| -1 | Runtime already started |
| -2 | Listener bind failed |
| -3 | Invalid identity or authentication configuration |

## Connecting Nodes

After starting the local node, connect to a peer:

```mesh
fn main() do
  Node.start("app@localhost:4000", "my_cookie")
  let status = Node.connect("worker@localhost:4001")
  if status == 0 do
    println("connected to worker")
  else
    println("connection failed: #{status}")
  end
end
```

`Node.connect` returns `0` when the authenticated session is established and the peer's global names resolve locally. Errors: `-1` (local node not started), `-2` (TCP connection failed), or `-3` (invalid input or handshake failed).

### Querying the Cluster

Inspect the current node and its authenticated peers:

```mesh
fn main() do
  Node.start("app@localhost:4000", "my_cookie")
  Node.connect("worker@localhost:4001")

  let me = Node.self()
  println("I am: ${me}")

  let nodes = Node.list()
  println("Connected nodes: ${nodes}")
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Node.self()` | `String` | Current node name, or `""` before clustered startup |
| `Node.list()` | `List<String>` | Authenticated connected node names |

## Remote Actors

Connected nodes can spawn remote actors and exchange messages. Mesh copies strings, lists, maps, structs, and other transferable values to the receiving actor. A PID still identifies its original process, so pass `self()` as a reply address:

```mesh
actor greeter() do
  receive do
    (reply_to, name) -> send(reply_to, "hello #{name}")
  end
  greeter()
end

actor asker() do
  send(Global.whereis("greeter"), (self(), "remote"))
  receive do
    reply -> println(reply)
  end
end
```

Functions and runtime handles (including database connections and pools) cannot leave their node. Sending a message containing one to a remote node returns `6` without delivery. See [send status codes](/docs/concurrency/#message-passing).

### Spawning on a Remote Node

Start an actor on a connected node with `Node.spawn`:

```mesh
actor worker(prefix :: String) do
  receive do
    msg -> println("#{prefix}: #{msg}")
  end
end

actor coordinator() do
  let pid = Node.spawn("worker@localhost:4001", worker, "remote")
  send(pid, "hello from app node")
end
```

`Node.spawn` takes the actor's ordinary arguments, currently limited to `Int`, `Float`, `Bool`, `String`, `Pid`, or `Unit`. The target program must define the actor under the same name, even if it never spawns it locally. Its message type must be resolved there by a typed spawn or message use (for example, `"relayed " <> text` makes it a `String`); otherwise the compiler reports E0079. Call remote spawn from an actor, which waits cooperatively for the reply. Failure (missing connection, unsupported argument, or unknown actor) returns PID `0` (`<0.0>`), which equals no process. For example, test `pid == Process.whereis("none-such")` if that name is absent.

The compiler requires a `String` node name and arguments matching the actor's parameters. Remote spawn returns the actor's `Pid<M>`. The compiler rejects sends of the wrong type.

### Spawning with Links

`Node.spawn_link` is the remote equivalent of `spawn_link`. It spawns an actor and links it bidirectionally to its caller. Abnormal exits propagate across the link:

```mesh
actor task() do
  receive do
    _ -> println("task completed")
  end
end

actor coordinator() do
  let pid = Node.spawn_link("worker@localhost:4001", task)
  send(pid, "start")
end
```

## Local Process Registry

`Process.register(name, pid)` returns `0` on success and `1` on failure.
`Process.whereis(name)` returns PID `0` if absent. Local names are not
replicated. See the [local registration example](/docs/concurrency/#process-names-and-shutdown).
Use `Global` only when peers need to resolve the actor's name.

## Global Registry

Connected nodes keep complete replicas of the global name table. Changes are broadcast and lookups resolve locally.

### Registering a Name

Register a name with `Global.register`:

```mesh
actor db_service() do
  receive do
    message -> println("query: " <> message)
  end
end

fn main() do
  Node.start("app@localhost:4000", "my_cookie")

  let pid = spawn(db_service)
  Global.register("db_service", pid)
  println("Registered as db_service")
end
```

### Looking Up a Name

Look up a name on a connected peer:

```mesh
fn main() do
  Node.start("app@localhost:4000", "my_cookie")
  Node.connect("db@localhost:4001")

  let pid = Global.whereis("db_service")
  send(pid, "query")
end
```

`Global.whereis` needs no network call. PID `0` means no live registration is known.

### Unregistering a Name

Remove a global name with `Global.unregister`:

```mesh
actor temp_worker() do
  receive do
    _ -> nil
  end
end

fn main() do
  Node.start("app@localhost:4000", "my_cookie")

  let pid = spawn(temp_worker)
  Global.register("temp_worker", pid)
  # ... do some work ...
  Global.unregister("temp_worker")
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Global.register(name, pid)` | `Int` | Register globally; `0` is success and `1` is failure |
| `Global.whereis(name)` | `Pid` | Resolve locally from the replicated registry; `0` means absent |
| `Global.unregister(name)` | `Int` | Remove a name; `0` is success and `1` means absent |

### Automatic Cleanup

On process exit or node disconnect, the runtime removes the names owned by the exiting process or disconnected node and broadcasts the change to remaining nodes. No manual cleanup is needed.

## Node Monitoring

`Node.monitor(name, message)` sends `message` to the calling actor once when the named node disconnects, or immediately if disconnected. Returns `0` on success and `1` before node startup. The supplied message must be one of that actor's messages. Call only from an actor.

`Process.monitor(pid, message)` also watches remote PIDs. The message arrives on process exit or node disconnect. See [links and monitors](/docs/concurrency/#linking-and-monitoring).

## API Reference

| Function | Returns | Description |
|----------|---------|-------------|
| `Node.start_from_env()` | `Result<BootstrapStatus, String>` | Bootstrap standalone or clustered runtime state |
| `Node.start(name, cookie)` | `Int` | Manually start a named node; `0` is success |
| `Node.connect(name)` | `Int` | Connect and authenticate; `0` is success |
| `Node.self()` | `String` | Current node name |
| `Node.list()` | `List<String>` | Connected node names |
| `Node.spawn(node, actor, args...)` | `Pid<M>` | Spawn remotely; `0` signals failure. Arguments and messages are checked against the actor |
| `Node.spawn_link(node, actor, args...)` | `Pid<M>` | Spawn remotely and link, checked like `Node.spawn` |
| `Node.monitor(name, message)` | `Int` | Send the calling actor `message` when node `name` disconnects; `0` is success and `1` is failure |
| `Process.register(name, pid)` | `Int` | Register a local process |
| `Process.whereis(name)` | `Pid` | Resolve a local process |
| `Global.register(name, pid)` | `Int` | Register a process name cluster-wide |
| `Global.whereis(name)` | `Pid` | Resolve a global process name |
| `Global.unregister(name)` | `Int` | Remove a global registration |

## Next Steps

- [Autonomous Clusters](/docs/autonomous-clusters/) -- configure runtime-owned adaptive routing and capacity management
- [Distributed Proof](/docs/distributed-proof/) -- run the autonomous Docker/PostgreSQL release gate
- [Concurrency](/docs/concurrency/) -- actors, supervision, and services on a single node
- [Developer Tools](/docs/tooling/) -- formatter, REPL, package manager, and editor support
