---
title: Concurrency
description: Actors, typed messages, services, supervision, jobs, timers, channels, and process lifecycle in Mesh
---

# Concurrency

Mesh runs lightweight, isolated actors that communicate by message passing. Jobs, timers, and bounded channels also support work that needs no long-lived actor.

For cluster-wide concurrency and elasticity, see [Autonomous Clusters](/docs/autonomous-clusters/).

## The Actor Model

Each actor has its own heap and mailbox. Actors run concurrently without shared memory, which avoids shared-memory data races and corruption. An unlinked actor's crash does not bring down other actors. Keep synchronous service dependencies acyclic to avoid deadlock.

## Spawning Actors

Define an actor with the `actor` keyword and start it with `spawn`:

```mesh
actor greeter() do
  receive do
    _ -> println("actor received")
  end
end

fn main() do
  let pid = spawn(greeter)
  send(pid, 1)
  println("main done")
end
```

`spawn` starts an actor concurrently and returns a PID (process identifier) for sending it messages. Pass actor parameters as additional arguments:

```mesh
actor counter(total :: Int) do
  receive do
    amount -> counter(total + amount)
  end
end

fn main() do
  let pid = spawn(counter, 0)
  send(pid, 5)
end
```

Mesh infers `Pid<T>` from the actor's received message type and rejects sends of the wrong type at compile time. Inside an actor, `self()` returns its PID.

PIDs support `==` and `!=`. Interpolation displays a PID as `<0.12>` or `<node.id.creation>` for a remote PID. Failed lookups and remote spawns return PID `0` (`<0.0>`), which names no process. Sends to it deliver nothing.

### Keep communicating actors on one worker

Ordinary `spawn` queues normal-priority work in a shared queue. Busy workers briefly give less occupied workers a chance to start the next actor. Once a coroutine starts, it stays on its worker.

Use `spawn grouped` for actors that communicate frequently on one node. A grouped spawn from `main` or an ordinary actor starts a new group on one active worker. The scheduler distributes new groups across active workers. A grouped spawn within a group joins its worker. Each actor retains its own PID, mailbox, and heap.

```mesh
actor increment(requester :: Pid<Int>) do
  receive do
    value -> send(requester, value + 1)
  end
end

actor pair(requester :: Pid<Int>) do
  let counter = spawn grouped(increment, self())
  send(counter, 41)
  receive do
    result -> send(requester, result)
  end
end

actor coordinator() do
  let _ = spawn grouped(pair, self())
  receive do
    result -> println("#{result}")
  end
end

fn main() do
  spawn(coordinator)
end
```

The compiler checks that grouped code yields or returns without blocking the worker. It rejects native calls, blocking I/O, and calls through unknown function values. Use ordinary `spawn` for these operations, but a blocking ordinary actor can also delay a group on the same worker.

At optimization level 2 or higher, an untimed scalar grouped receive loop can run on the worker stack, saving its arguments between messages. The actor retains its PID and mailbox. Other handlers use coroutines. Build with `MESH_GROUPED_STEP=0` to compare the implementations.

Grouped actors cannot [send to another node](#message-passing). When the active worker count falls, existing groups stay on their workers and new groups use the remaining active workers.

## Message Passing

Use `send` to deliver a message and `receive` to wait for one:

```mesh
actor worker() do
  receive do
    _ -> println("worker done")
  end
end

fn main() do
  let w1 = spawn(worker)
  let w2 = spawn(worker)
  let w3 = spawn(worker)
  send(w1, 1)
  send(w2, 2)
  send(w3, 3)
  println("main sent all")
end
```

Actors process mailbox messages one at a time. `receive` waits for the next message and matches it like `case`, with patterns and `when` guards. The arms must cover the actor's message type.

`send` returns a status code:

| Code | Meaning |
| --- | --- |
| 0 | Enqueued locally (does not guarantee handler execution) or written to the remote connection |
| 1 | Missing target |
| 2 | Full mailbox |
| 3 | Message exceeds mailbox byte limit |
| 4 | Remote node unavailable |
| 5 | Remote write failed |
| 6 | Remote message contains a function or runtime handle, which cannot leave its node |
| 7 | Grouped actor attempted a remote send |

Pipe the PID with `pid |> send(message)` or the message with `message |2> send(pid)`.

Inside an actor body, postfix `?` unwraps `Some` or `Ok` and continues. On `None` or `Err`, it ends the actor normally without running later statements.

To continue receiving messages, call the actor again with its updated state. An arm that does not call it again ends the actor:

```mesh
type Command do
  Add(amount :: Int)
  Report
  Stop
end

actor tally(total :: Int) do
  receive do
    Add(amount) when amount > 0 -> tally(total + amount)
    Add(_) -> tally(total)
    Report ->
      println("total: #{total}")
      tally(total)
    Stop -> println("stopped at #{total}")
  end
end

fn main() do
  let pid = spawn(tally, 0)
  send(pid, Add(5))
  send(pid, Add(-2))
  send(pid, Report)
  send(pid, Stop)
  Timer.sleep(50)
end
```

A receive timeout uses milliseconds. The expression returns the value of the matching message arm or the timeout arm:

```mesh
actor worker() do
  let result = receive do
    value -> value
    after 1_000 -> 0
  end

  println("#{result}")
end
```

An actor can call a function in a receive arm:

```mesh
fn count_loop(n :: Int, target :: Int) -> Int do
  if n >= target do
    n
  else
    count_loop(n + 1, target)
  end
end

actor worker() do
  receive do
    _ -> println("${count_loop(0, 100)}")
  end
end

fn main() do
  let pid = spawn(worker)
  send(pid, 1)
end
```

## Linking and Monitoring

Link actors to propagate abnormal exits:

```mesh
actor linked_worker() do
  receive do
    _ -> println("linked worker done")
  end
end

actor linker() do
  let worker = spawn(linked_worker)
  link(worker)
  receive do
    message -> send(worker, message)
  end
end

fn main() do
  let linker_pid = spawn(linker)
  send(linker_pid, 1)
end
```

- `link(pid)` links actors bidirectionally. An abnormal exit ends both; a normal exit removes the link. Only supervisors observe exit signals, not actor `receive` arms.
- `Process.monitor(pid, message)` sends the caller `message`, one of its own messages, when the watched process ends for any reason or immediately if absent. The monitor is one-way and returns a reference. A monitor notification does not guarantee that the PID has already left the local process table. A concurrent send can still return status `0` before the PID is removed.
- `Process.demonitor(reference)` removes a monitor before delivery. Returns `0` on success or `1` for an unknown reference.

```mesh
actor worker() do
  receive do
    n -> println("working on #{n}")
  end
end

actor watcher() do
  let pid :: Pid<Int> = spawn(worker)
  Process.monitor(pid, "worker ended")
  send(pid, 1)
  receive do
    text -> println(text)
  end
end
```

Supervisors use links to detect and restart failed actors.

Use a termination callback for cleanup:

```mesh
actor worker() do
  receive do
    _ -> println("work complete")
  end

  terminate do
    println("cleaning up")
  end
end
```

## Supervision

A `supervisor` starts and monitors children under a restart policy:

```mesh
actor worker() do
  receive do
    _ -> println("worker got message")
  end
end

supervisor WorkerSup do
  strategy: one_for_one
  max_restarts: 3
  max_seconds: 5

  child w1 do
    start: fn -> spawn(worker) end
    restart: permanent
    shutdown: 5000
  end
end

fn main() do
  let sup = spawn(WorkerSup)
  println("supervisor started")
end
```

### Supervision Strategies

| Strategy | Behavior |
|----------|----------|
| `one_for_one` | Only the failed child is restarted |
| `one_for_all` | All children are restarted when one fails |
| `rest_for_one` | The failed child and all children started after it are restarted |
| `simple_one_for_one` | Accepted template strategy; dynamic child start/terminate operations are not exposed by the current Mesh source API |

### Child Specifications

Each `child` block configures one actor:

| Option | Purpose |
|--------|---------|
| `start` | Function that spawns the child actor |
| `restart` | Restart policy: `permanent` (always), `transient` (only on abnormal exit), `temporary` (never) |
| `shutdown` | Positive milliseconds to wait for graceful shutdown, or `brutal_kill` |

### Restart Limits

Defaults: `one_for_one`, `max_restarts: 3`, and `max_seconds: 5`. If the restart count exceeds `max_restarts` within `max_seconds` seconds, the supervisor shuts down, escalating the failure to its parent supervisor.

### Runtime Errors and Panics

Runtime errors (such as an out-of-bounds `List.get` or `head` on an empty list) and [`panic(message)`](/docs/stdlib/) end the failing actor. Mesh writes an `R0001` diagnostic to standard error. Unlinked actors keep running; supervisors follow the child restart policy:

```mesh
actor worker() do
  receive do
    0 -> panic("cannot handle 0")
    n -> println("handled #{n}")
  end
  worker()
end

fn main() do
  let pid = spawn(worker)
  send(pid, 1)
  send(pid, 0)
  Timer.sleep(100)
  println("main still running")
end
```

Expected output: `handled 1`, `[R0001] Error: cannot handle 0` on standard error, and `main still running`. A failure in `main` exits with status 101.

## Services (GenServer)

A service is a stateful actor with synchronous calls and asynchronous casts (the GenServer pattern):

```mesh
service Counter do
  fn init(start_val :: Int) -> Int do
    start_val
  end

  call GetCount() :: Int do |count|
    (count, count)
  end

  call Increment(amount :: Int) :: Int do |count|
    (count + amount, count + amount)
  end

  cast Reset() do |_count|
    0
  end
end

fn main() do
  let pid = Counter.start(10)
  let c1 = Counter.get_count(pid)
  println("${c1}")
  let c2 = Counter.increment(pid, 5)
  println("${c2}")
  Counter.reset(pid)
  let c3 = Counter.get_count(pid)
  println("${c3}")
end
```

### Service Anatomy

- `init` returns the initial state.
- `call` receives the current state and returns `(new_state, reply)`.
- `cast` receives the current state and returns the new state without replying.

### Starting and Calling Services

The compiler generates snake_case methods from PascalCase handlers.
The `Counter` example above exposes these methods:

| Method | Purpose |
|------------|-----------------|
| `Counter.start(10)` | Starts the service with initial value |
| `Counter.get_count(pid)` | Calls the `GetCount` handler |
| `Counter.increment(pid, 5)` | Calls the `Increment` handler |
| `Counter.reset(pid)` | Casts the `Reset` handler |

If `init` takes no arguments, use `start()`:

```mesh
service Accumulator do
  fn init() -> Int do
    0
  end

  call Add(n :: Int) :: Int do |state|
    (state + n, state + n)
  end
end

fn main() do
  let pid = Accumulator.start()
  Accumulator.add(pid, 1)
  Accumulator.add(pid, 2)
  let result = Accumulator.add(pid, 3)
  println("${result}")
end
```

Mesh copies arguments and replies between actors. A reply remains valid after the service changes state or stops.

Use a cast, direct message, or job if the caller must not wait for a service response.

A call waits only for its own reply and leaves the caller's mailbox messages queued. The caller panics if the service has stopped, stops before replying, or has a full mailbox.

## Jobs

`Job` runs short-lived work in the current runtime and reports failures through `Result`. Restarting loses pending jobs and uncollected results. The caller chooses whether to retry. Use [`Jobs`](#durable-jobs) for durable work.

```mesh
fn main() do
  let job = Job.async(fn() -> 21 * 2 end)
  case Job.await_timeout(job, 1_000) do
    Ok(value) -> println("#{value}")
    Err(error) -> println("job failed: #{error}")
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Job.async(fn)` | `Pid<T>` | Run a zero-argument function in an actor of its own |
| `Job.await(job)` | `Result<T, String>` | Wait without a timeout |
| `Job.await_timeout(job, timeout_ms)` | `Result<T, String>` | Wait up to the given number of milliseconds |
| `Job.map(values, fn)` | `List<Result<U, String>>` | Run one job per list element and return results in input order |

Await a job from the actor that started it. Each reply can be read once. Separate reply storage protects results from full mailboxes. Each caller can buffer 1,024 uncollected `Job.async` replies and 8 MiB of copied reply data. Mesh reserves actively awaited replies. If an unawaited reply exceeds the buffer limits, a later await returns `Err("job result unavailable")` even if the job already changed external state.

A job panic returns `Err` to its caller. If the caller fails, Mesh stops linked jobs. A timeout leaves the job running, and sleeping jobs can delay process exit after `main` returns. `Job.map` reserves its own replies.

## Durable jobs

`Jobs` stores work in PostgreSQL and can commit an enqueue with an application write in the same database. A namespace groups queues in the database. Processes serving the same queues must use the same namespace. Processes with write access to the same Jobs tables share authority. Use separate databases for mutually untrusted applications.

The PostgreSQL proof requires PostgreSQL 14 or later. The compatibility workflow targets 17.11, 18.7, and 19.0 with verified TLS and SCRAM on Linux x64 and macOS arm64, not Windows. See the [comparison guide](https://github.com/snowdamiz/mesh-lang/blob/main/docs/durable-jobs-parity-evidence.md) for workloads and results.

Run `Jobs.migrate(pool)` before starting workers on a new database or after upgrading Mesh. It creates the tables and updates the queue functions. Workers claim jobs matching their registered worker names and payload versions. Keep versions required by outstanding jobs available during rolling deploys.

If your database revokes default function access, grant upgraded workers `EXECUTE` on `mesh_jobs.try_renew(text, uuid, uuid, bigint)`, `mesh_jobs.settle_state(text, uuid, uuid, jsonb, boolean)`, and (for single claims) `mesh_jobs.claim_drain_v1(text, text, jsonb, bigint, bigint, jsonb)`. Keep legacy grants for existing workers. See [database roles](jobs-operations.md#assign-database-roles).

| Function | Result |
| --- | --- |
| `Jobs.migrate(pool)` | Initialize or migrate the jobs schema |
| `Jobs.enqueue(pool, namespace, spec)` | Commit one job or a JSON array of jobs and return the receipts as JSON |
| `Jobs.enqueue_in(conn, namespace, spec)` | Enqueue on a borrowed `PgConn` in its active transaction |
| `Jobs.start(pool, config, handler)` | Start a runner and return its handle |
| `Jobs.drain(pool, config, handler, options)` | Run a bounded drain and return its JSON report |
| `Jobs.status(runner)` | Read the local runner state as JSON |
| `Jobs.read_events(runner, limit)` | Read and remove up to `limit` events from an enabled runner buffer |
| `Jobs.local_control(runner, request)` | Change one queue on the local runner and return its status |
| `Jobs.stop(runner, grace_ms)` | Request shutdown and report the runner status when the runner stops or the grace period ends |
| `Jobs.join(runner)` | Wait for the runner to stop and return its final status |
| `Jobs.control(pool, namespace, request)` | Inspect jobs and control queues with a JSON operation |

Pass a JSON object for one job. The default queue is `default`, and payload version defaults to `1`. To retry an uncertain enqueue, reuse its `request_key` and spec until you know the commit outcome:

```mesh
fn create_order(conn :: borrow PgConn) -> Int!String do
  Pg.execute(conn, "INSERT INTO orders (id) VALUES ($1::bigint)", ["42"])?
  Jobs.enqueue_in(conn,
    "shop",
    json { worker: "send-receipt", args: json { order_id: 42 }, request_key: "order-42-receipt" })?
  Ok(42)
end

fn submit_order(pool :: PoolHandle) -> Int!String do
  Repo.transaction(pool, create_order)
end
```

The receipt is provisional inside `Repo.transaction`. Returning `Err` rolls back both writes. `Jobs.enqueue(pool, ...)` commits independently on a separate connection.

Schedule jobs with `delay_ms` or `scheduled_at_ms` (Unix epoch milliseconds). Priority runs from `0` (highest) to `9` (lowest). Jobs default to `max_attempts: 20` and `timeout_ms: 60000` (60 seconds). Set `backoff_base_ms` and `backoff_max_ms` for exponential retry delays.

Use `unique` to reuse a matching retained job. Policies accept `fields` (such as `worker`, `queue`, `args`, or `metadata`), JSON `keys`, `states`, `period_ms`, and `timestamp` (`inserted_at` or `scheduled_at`). `replace` can update selected fields of a match. Enqueue receipts include `id`, `effect_key`, `state`, `inserted`, and `conflict`. Request keys preserve the original receipt independently of job retention.

### Store large job arguments

PostgreSQL may spend CPU compressing large `args`, even if it stores them uncompressed. Before using LZ4, check that this query lists `lz4`:

```sql
SELECT enumvals FROM pg_settings WHERE name = 'default_toast_compression';
```

Before `Jobs.enqueue_in`, set LZ4 on the same transaction connection:

```mesh
let _ = Pg.execute(conn, "SET LOCAL default_toast_compression = 'lz4'", [])?
```

This applies to new values in columns with default compression. Commit or rollback restores the previous setting. See [PostgreSQL compression settings](https://www.postgresql.org/docs/17/runtime-config-client.html#GUC-DEFAULT-TOAST-COMPRESSION).

For consistently large, poorly compressible arguments, the table owner can disable compression of new arguments after `Jobs.migrate`:

```sql
ALTER TABLE mesh_jobs.jobs ALTER COLUMN args SET STORAGE EXTERNAL;
```

Both settings preserve eligibility for the [set-based enqueue writer](/docs/concurrency/jobs-operations#opt-in-to-set-based-enqueue-on-postgresql-17). `EXTERNAL` affects all queues sharing the table and can increase disk use for compressible data. Compare enqueue latency and `pg_column_size(args)` on representative payloads. Restore compression for future writes with `ALTER TABLE mesh_jobs.jobs ALTER COLUMN args SET STORAGE EXTENDED`. Existing values retain their representation until rewritten. See [PostgreSQL column storage](https://www.postgresql.org/docs/17/sql-altertable.html).

### Run workers and handle retries

`Jobs.start` takes a named `fn(String) -> String` handler in a compiled Mesh executable. By default (`execution: "fresh_process"`), each attempt runs in a fresh process with the inherited environment and its own actor registry and connection pools. Open connections and initialize dependencies inside the handler. Handler output goes to the runner's standard error. The JSON job contains `id`, `effect_key`, `worker`, `version`, `queue`, `args`, `metadata`, `attempt`, and `max_attempts`. Configure queue concurrency and accepted worker versions:

```mesh
fn handle_receipt(job :: String) -> String do
  let effect_key = Json.get(job, "effect_key")
  println("processing receipt with key #{effect_key}")
  Json.encode(json { action: "complete" })
end

fn start_receipts(pool :: PoolHandle) -> Int!String do
  Jobs.control(pool, "shop", json { action: "configure", queue: "default", concurrency: 4 })?
  let workers = Json.parse("""[{"worker":"send-receipt","version":1}]""")?
  Jobs.start(pool,
    json {
      namespace: "shop",
      queues: json { default: 4 },
      workers: workers,
      lease_ms: 30000,
      poll_ms: 250,
      shutdown_grace_ms: 15000
    },
    handle_receipt)
end
```

| Handler action | Effect |
| --- | --- |
| `complete` | Record success |
| `fail` with `reason` | Retry with the job's backoff, or discard after the last attempt |
| `retry_after` with `reason` and `delay_ms` | Retry after an explicit delay |
| `snooze` with `delay_ms` | Reschedule and preserve the attempt budget |
| `cancel` with `reason` | End the job as cancelled |
| `discard` with `reason` | End the job and leave the failure available for inspection |

The runner renews each claim's lease while the handler runs. Only a current, unexpired claim can settle. Recovery retries expired attempts until the budget is exhausted, then marks the job `discarded`. Exceptions and timeouts count as failures. Automatic retries keep the same `effect_key`; operator retries of terminal jobs start a new run with a new key.

Set `claim_batch: true` to claim up to 16 jobs in one batch before rotating to the next queue. Both local slots and database-wide concurrency limits apply. Continuous higher-priority arrivals can delay lower-priority jobs.

If an empty batch sees eligible work and capacity, the runner retries with a short delay that grows up to `poll_ms`. `Jobs.status` reports `batch_contention_hints`. PostgreSQL rechecks admission on every retry.

Budget two dedicated PostgreSQL sessions per batch runner: one to claim, one to renew and settle. PostgreSQL limits each job context to 16 MiB and each batch reply to 32 MiB. An oversized job appears in `last_error`; the runner continues to later jobs, and a batch drain can finish its remaining eligible work. Restricted workers need `EXECUTE` on `mesh_jobs.claim_batch_v1(text, text, jsonb, bigint, integer, bigint)` and `SELECT`, `INSERT`, and `UPDATE` on `mesh_jobs.batch_context_blocks`. Single-claim runners can coexist during rollout.

#### Use set-based batch claims

For set-based claims on long-running runners, set `claim_batch_strategy: "set_based"` and `claim_batch: true`. This works with both `Jobs.start` execution modes and fresh-process `Jobs.start_effects`. The runner validates the entire batch grant and waits for confirmed COMMIT before launching attempts. Each attempt settles in its own transaction after the process or actor exits.

Run `Jobs.migrate` as the schema owner. Apply the [optional set-based claim grant](https://github.com/snowdamiz/mesh-lang/blob/main/scripts/fixtures/jobs-set-based-claim-grant.sql) or grant batch workers `EXECUTE` on `mesh_jobs.claim_batch_set_v1(text, text, jsonb, bigint, integer, bigint)`. Keep cursor grants for size and encoding fallback. Both strategies enforce the same capacity and priority rules and can coexist with single claims.

To switch back on the next runner start, omit `claim_batch_strategy` or set it to `"cursor"` (the default). `Jobs.drain` uses a separate strategy. After an unacknowledged claim COMMIT, the runner launches none of the batch. Normal lease recovery handles any committed claims.

#### Wake runners after commits

Enable PostgreSQL wake hints with `listen: true` on long-running runners. Run `Jobs.migrate` first, then enable publishing on sessions that enqueue or resume queues. For example, use `ALTER ROLE app_writer IN DATABASE app_db SET mesh_jobs.publish_wakeups = 'on'` for new sessions or `SET LOCAL mesh_jobs.publish_wakeups = 'on'` within a transaction using `Jobs.enqueue_in`. Listening and publishing default to off and operate independently.

Each listener needs an additional PostgreSQL session outside the pool, separate from batch claim sessions. Use a direct connection or session pooler. For transaction poolers or poll-only mode, set `listen: false`. Drain runners never subscribe.

The runner scans after each successful `LISTEN` commit, including reconnects. Hints contain fixed-size namespace and queue hashes. Notifications are visible to database users. PostgreSQL rows determine claims and the database clock determines due deadlines. Fallback polling continues through outages and missed hints. With listening enabled, fallback uses `poll_ms` plus up to 20% jitter. Poll-only cadence is unchanged. The `wakeups` status reports subscription state and scan counts by subscription, notification, due timer, or fallback poll.

Notifications roll back with their transaction. A full notification queue can reject the entire commit. Monitor `pg_notification_queue_usage()`. Transactions that publish hints cannot use two-phase commit. See [PostgreSQL NOTIFY documentation](https://www.postgresql.org/docs/current/sql-notify.html).

A locked job row delays its renewal or acknowledgement without blocking processing of other attempts. Its claim can expire while locked. Recovery waits for the lock to release.

Jobs retry unacknowledged claims until attempts run out. A claim can consume an attempt before launch if the runner loses its commit reply. An effect can also succeed before its acknowledgement fails. Pass `effect_key` to downstream idempotency mechanisms, or record it in the same transaction as the effect when they share a database.

The runtime terminates fresh attempt processes on timeout, lease loss, or runner loss, even in a blocked native call if the watchdog can run. A suspended host can miss renewals and resume after another runner claims the job. External requests may finish after termination. Deduplicate across automatic retries with the same `effect_key`.

Deploy versioned executable paths so draining runners can still launch handlers. Stop pre-isolation runners to apply hard timeouts to all new attempts. Scheduled and retryable jobs keep their arguments and deadlines.

On `SIGTERM` or `Jobs.stop`, the runner stops claiming and lets attempts finish within the grace period. Afterward, it terminates fresh processes and requests cooperative cancellation of shared-process actors. `Jobs.stop` can return `stopping` during cleanup. `drained` indicates whether any local claims or attempts remain. Claims with unknown commit outcomes can persist until lease expiry.

`Jobs.join` can wait past the grace period. It returns `stopped` after all local attempts exit and PostgreSQL work (including maintenance) finishes. Join every runner before closing its PostgreSQL pool.

`Jobs.status`, `Jobs.join`, and `Jobs.stop` report cumulative PostgreSQL-confirmed settlements in `outcomes`: `completed`, `cancelled`, `discarded`, `retryable`, `scheduled`, and `released_unstarted`. Their sum is `finished`. Top-level `scheduled` counts cron enqueues, `stale_acks` counts acknowledgements that wrote nothing, and `recovered` counts expired attempts handled by this runner.

`peak_queued_context_bytes` is the largest total size of confirmed context strings awaiting launch in one claim response. PostgreSQL response framing and other process memory have separate limits.

Use a writable primary with `synchronous_commit = on` or stronger and enough connections for handlers, application transactions, and runner I/O. Failover durability depends on PostgreSQL storage, replication, and failover configuration. Schedules and lease expiry use the primary clock.

#### Run trusted handlers in the application process

Set `execution: "trusted_shared_process"` on an ordinary long-running `Jobs.start` runner to run each attempt as an application actor. Attempts share its scheduler, environment, credentials, and output streams. Deploy one trust domain per process. `Jobs.start_effects`, `Jobs.drain`, and `Jobs.start` with `drain: true` require fresh processes.

To record one receipt per business key, provision a separate application login per tenant. As schema owner, create `tenant_app.receipts (receipt_key text PRIMARY KEY)` and grant the handler login schema usage and insert privileges on `receipt_key`. Set its `statement_timeout` and `lock_timeout`. Keep queue credentials separate and other tenants' credentials out of the process. The producer's business key stays the same even across an operator retry with a new `effect_key`.

```mesh
fn record_receipt(key :: String) -> Int!String do
  let params = [key]
  let app = Pg.connect(Env.get("TENANT_APP_DATABASE_URL", ""))?
  let written = Pg.execute(app,
    "INSERT INTO tenant_app.receipts(receipt_key) VALUES ($1) ON CONFLICT DO NOTHING",
    params)
  Pg.close(app)
  written
end

fn receipt_key(job :: String) -> String!String do
  let args = Json.object_get(Json.parse(job)?, "args")?
  let key = Json.as_string(Json.object_get(args, "receipt_key")?)?
  if key == "" || String.length(key) > 128 do
    Err("invalid receipt key")
  else
    Ok(key)
  end
end

fn handle_trusted_receipt(job :: String) -> String do
  case receipt_key(job) do
    Err(_) -> Json.encode(json { action: "discard", reason: "invalid receipt key" })
    Ok(key) ->
      case record_receipt(key) do
        Ok(_) -> Json.encode(json { action: "complete" })
        Err(_) -> Json.encode(json { action: "fail", reason: "receipt write unconfirmed" })
      end
  end
end

fn start_trusted_receipts(queue_pool :: PoolHandle) -> Int!String do
  let workers = Json.parse("""[{"worker":"record-receipt","version":1}]""")?
  Jobs.start(queue_pool,
    json {
      namespace: "tenant-a",
      queues: json { default: 1 },
      workers: workers,
      execution: "trusted_shared_process"
    },
    handle_trusted_receipt)
end
```

Run `Jobs.migrate` as queue schema owner before starting. Enqueue worker `record-receipt` with arguments like `{"receipt_key":"order-47"}`.

Set a job timeout and limit database and network waits. Yield between units of work with cooperative operations such as `Timer.sleep`. Keep resources requiring explicit shutdown in application code and finish synchronous connection use before yielding. Keep work inside the handler actor; spawned actors or external work can outlive the attempt.

Cancellation, timeout, lease loss, and stop can end an actor at a scheduling boundary. Synchronous database or native calls occupy their worker until they return. The runner holds the attempt slot until actor exit. `Jobs.stop` can report undrained work after its grace period. Wait for `Jobs.join` before closing application and queue pools. A Mesh panic fails the attempt. A native abort or process exit kills the runner and all its in-flight actors. Other runners recover their leases.

Queue settlement checks the Jobs lease token, but the example's application transaction uses ordinary tenant SQL privileges. It can commit after cancellation or lease expiry, even during a replacement attempt. Replay the same business key after an uncertain commit. On supported GNU/Linux targets, `Jobs.start_effects` uses a fresh process and a configured fence that checks the lease at the application write.

### Read runner events

Enable the reader with `event_buffer` (1–1024 events) and JSON-lines logging to standard error with `event_log: true`. Both default to disabled and operate independently.

`Jobs.read_events(runner, limit)` returns `Result<String, String>` with JSON fields `events` (array), cumulative `dropped`, and `closed`. Use a limit of 1–128. Reading removes events from the shared buffer. Poll again after an empty batch with `closed: false`. After runner exit and buffer drain, the reader returns `closed: true`. Unknown runners or disabled readers return errors.

Events have `version: 1`, `runner_id`, `event`, and `observed_at_ms` (runner clock). Attempt events include an `attempt` object with job ID, opaque attempt ID, attempt number, and timing. One attempt ID identifies all events for a claim and changes on the next claim, even if snooze preserves the number. `queue_wait_ms` measures scheduled time to claim observation (PostgreSQL clock). `handler_duration_ms` measures local launch to observed result or termination. Missing timings are JSON `null`.

| Event | Meaning |
| --- | --- |
| `runner_started`, `runner_stopped` | The local dispatcher started or finished its work. |
| `attempt_started` | PostgreSQL confirmed the claim and the runner launched a worker. |
| `settlement_committed` | PostgreSQL confirmed the new disposition. A retry at exhaustion reports `discarded`, and a committed operator cancellation takes precedence over a handler outcome. |
| `lease_lost` | The local lease deadline elapsed or the database reported that the runner no longer owned the lease. |
| `ack_stale` | PostgreSQL confirmed that this acknowledgement applied no write. |
| `ack_uncertain` | The runner could not confirm the result of this acknowledgement. A subsequent retry uses the same lease token. A stale reply to that retry leaves the earlier result unknown to the runner. |
| `storage_failure` | A storage operation failed. The event includes an operation name with a fixed set of possible values. |
| `maintenance` | PostgreSQL confirmed a positive count from `recover`, `cron`, or `prune`. The count uses the same definition as the corresponding runner status field. |

Acknowledgement events include the `submission` number, `handler_duration_ms`, and nullable `failure_kind` (`handler_failure`, `invalid_outcome`, `worker_failure`, `timeout`, `shutdown`, or `lease_lost`). Events omit arguments, metadata, credentials, lease tokens, and raw error text. Keep job and attempt IDs out of metric labels.

Each sink drops new events when full. Loggers buffer 128 events per runner plus the active write. A process supports up to 16 active logger threads. With either sink enabled, status includes `events_dropped` and `event_logs_dropped`. The latter includes events lost to write failures and events skipped afterward, and can increase after `Jobs.join`. The runner never waits for either sink. Overflow can hide the final event, and process exit can interrupt pending log writes.

With either sink enabled, status includes an `event_buffer_bytes` object with `reader` and `logger` entries (`null` for a disabled sink). Each occupied slot counts the bytes of an in-memory event and full attempt identity, including job and attempt ID strings, even when the identity is absent or shared. `upper_bound_bytes` is the byte charge for a full channel. `sampled_peak_bytes` is the highest observed occupancy in these units and can miss peaks between samples. These counts exclude unused slots, channel and allocation overhead, and records already removed for reading or logging.

### Inspect and operate queues

Call `Jobs.local_control` and `Jobs.status` in the runner's owning process. Local actions require `queue`:

| Local action | Behavior |
| --- | --- |
| `start` | Add a queue or start it again. An optional `limit` defaults to the prior limit or one for a new queue |
| `pause`, `resume` | Change admission on this runner while existing attempts continue |
| `scale` | Set the local `limit`. Existing attempts may finish before the new limit takes effect |
| `stop` | Begin draining this queue with optional `grace_ms`. Check its status for `stopped` before starting it again |

Queue status fields are `state`, `limit`, `in_flight`, `pending_claims`, and `drained`. Local settings reset from config on restart. Drain mode uses its startup queues.

Pass JSON with an `action` and its required fields to `Jobs.control`, such as `json { action: "pause", queue: "default" }` to stop claims while attempts continue. New queues allow one concurrent attempt across all runners. Use `configure` or `scale` to change that limit. Local limits still apply.

| Action | Fields |
| --- | --- |
| `configure`, `scale` | `queue`, `concurrency` |
| `pause`, `stop` | `queue` |
| `start`, `resume` | `queue` |
| `get` | `id` for a job or `queue` for a queue |
| `list` | Optional `queue`, `worker`, `state`, `after_id`, `limit` |
| `search` | Optional `filter` with `queue`, `worker`, `state`, and `limit`, plus an optional top-level `after_id` |
| `list_queues` | Optional `after`, `limit` |
| `queue_stats` | `queue`. Returns counts by state and the age of the oldest due job |
| `inspect_queue` | `queue`. Returns the queue limit, state, number of executing rows, and namespace pause flag |
| `namespace_status`, `pause_namespace`, `resume_namespace` | Apply to the namespace passed to `Jobs.control` |
| `cancel`, `retry`, `discard`, `suspend`, `resume`, `delete` | `id` |
| `cancel_all`, `retry_all` | Optional `filter` object with `queue`, `worker`, `state`, `limit` |
| `delete_all` | `filter` with a queue, worker, or terminal state, and optional `limit`. Deletes terminal jobs only |
| `update` | `id` and a `patch` with any of `args`, `metadata`, `tags`, `priority`, `timeout_ms`, `scheduled_at_ms`, or `delay_ms` |
| `run_now` | `id` of a scheduled or retryable job. Makes that job due on the primary's clock |
| `reschedule` | `id` and either `delay_ms` or a UTC `scheduled_at_ms` |
| `prune` | `before_ms` or `max_age_ms`, with optional `queue` and `limit` |
| `schedule` | `name`, `expression`, `job`, and optional `timezone`, `misfire`, `lookback_minutes` |
| `unschedule` | `name` |
| `list_schedules` | Optional `after`, `limit` |

`get` returns the job and error history. `list` and `search` return ID-ordered summaries; pass the last ID as `after_id` for the next page. Cancelling an executing job records intent. The runner stops the attempt upon observing it, or recovery settles the cancellation after lease expiry.

`pause_namespace` pauses admission for all queues, including new queues, without changing queue settings or interrupting attempts. `resume_namespace` restores admission for active queues. `update` and `run_now` fail for locked, missing, or ineligible jobs. Both preserve effect key and attempt budget. Rescheduling via `update` leaves suspended jobs suspended.

Set `prune_max_age_ms` in the runner config to prune old terminal jobs in bounded batches. Otherwise they remain until manual prune or delete. See [maintenance limits](jobs-operations.md#set-maintenance-limits). With `drain: true`, `Jobs.start` recovers expired claims and processes eligible due work, without cron or pruning. It leaves future jobs scheduled. Wait with `Jobs.join`.

### Run a bounded drain

`Jobs.drain` takes the same named handler and config as `Jobs.start`. Specify a `namespace` and separate drain options:

```mesh
fn drain_receipts(pool :: PoolHandle, config :: String) -> String!String do
  Jobs.drain(pool, config, handle_receipt,
    json { max_jobs: 25, recursive: false, on_error: "stop" })
end
```

The drain recovers up to `max_jobs` expired attempts for the selected queues and worker versions before claiming. It runs each attempt in a fresh process and waits for settlement before the next claim. Queue state and database concurrency limits apply.

| Option | Meaning |
|--------|---------|
| `max_jobs` | Required. Limits the call to 1–1000 claims, including retries. Recovery counts separately. |
| `cutoff_ms` | Optional inclusive UTC epoch timestamp in milliseconds. The drain may claim jobs scheduled through this time, including future jobs. When omitted, each claim uses PostgreSQL's current time. |
| `recursive` | Required. With `false`, the drain takes up to `max_jobs` eligible IDs in priority, schedule, and insertion order at the start and attempts each at most once. With `true`, it can also claim newly eligible jobs until it reaches the budget. |
| `on_error` | Required. `"stop"` stops after a committed retryable or discarded result. `"continue"` allows the drain to claim more jobs. Both return settlement counts. A claim, launch, or unconfirmed settlement error returns `Err`. |

The report includes `claimed`, `finished` (committed outcomes for this call's claims), `outcomes`, and `recovered`. `budget_hit` means the claim budget ran out. `remaining` means eligible or executing work exists in the selected active queues through the cutoff at the final PostgreSQL query. Another runner holding capacity, locked rows, or a drain limited to initial IDs can leave work remaining. `stop_reason` is `budget`, `job_error`, `idle`, or `shutdown`. An idle pass with no claim leaves unavailable work for another call.

Use a separate namespace per test. See [Testing durable jobs](/docs/testing/#testing-durable-jobs) for enqueue assertions and direct handler tests.

See the [Jobs operations runbook](jobs-operations.md) for maintenance, grants, recovery, and concurrent reindex.

### Recurring jobs

`schedule` accepts five-field cron expressions or aliases such as `@daily`. Time zones use IANA names (such as `America/New_York`). The default is `Etc/UTC`. Runners enqueue occurrences and advance the cursor in one transaction. Cron skips nonexistent spring clock-change minutes and can enqueue jobs for both occurrences of a repeated fall minute.

`misfire` controls missed occurrences within `lookback_minutes` (up to 1,440). `skip` checks the current minute, `coalesce` picks the latest match, and `catch_up` enqueues all matches in order. `@reboot` enqueues once per namespace activation. A new activation begins after 60 seconds without a committed scheduler heartbeat.

## Timers

Timers use monotonic deadlines. Sleeping actors yield their workers.

| Function | Returns | Description |
|----------|---------|-------------|
| `Timer.sleep(milliseconds)` | `Unit` | Suspend the current actor until the delay expires |
| `Timer.send_after(pid, milliseconds, message)` | `Unit` | Deliver a typed message after a delay |
| `Timer.apply_after(milliseconds, function)` | `Unit` | Call a zero-argument function after a delay, in an actor of its own |

```mesh
actor reminder() do
  receive do
    message -> println(message)
    after 5_000 -> println("no reminder received")
  end
end

fn main() do
  let pid = spawn(reminder)
  Timer.send_after(pid, 100, "time to stretch")
  Timer.sleep(200)
end
```

`Timer.send_after` delivers a plain actor message, not the tag a service uses to dispatch casts. To reach a service, schedule a function that calls its generated cast method:

```mesh
service Writer do
  fn init(start :: Int) -> Int do
    start
  end

  cast Flush(reason :: String) do |flushed|
    println("flush: #{reason}")
    flushed + 1
  end
end

fn main() do
  let writer = Writer.start(0)
  Timer.apply_after(100, fn () -> Writer.flush(writer, "timer") end)
  Timer.sleep(200)
end
```

The callback runs in its own unlinked actor, so failure does not stop the caller. It retains captured values until it finishes. Like `send_after`, a pending timer does not keep the program alive once `main` returns and all remaining actors are idle.

## Bounded Channels

`Channel<T>` is a bounded in-process queue for values of type `T`. Any type is allowed. Creation and queue operations return `Result`. Producers never wait for space.

```mesh
fn round_trip(value :: Int) -> Int!String do
  let channel = Channel.bounded_bytes(128, 1_024, :reject_newest)?
  Channel.try_send(channel, value)?
  let timeout = Duration.millis(10)?
  Channel.recv(channel, timeout)
end

fn main() do
  case round_trip(42) do
    Ok(value) -> println("#{value}")
    Err(error) -> println(error)
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Channel.bounded(item_capacity, policy)` | `Result<Channel<T>, String>` | Create a queue bounded by item count |
| `Channel.bounded_bytes(item_capacity, byte_capacity, policy)` | `Result<Channel<T>, String>` | Apply both item and byte bounds |
| `Channel.try_send(channel, value)` | `Result<Int, String>` | Enqueue a value immediately or report backpressure |
| `Channel.recv(channel, timeout_nanos)` | `Result<T, String>` | Dequeue, waiting for at most that many nanoseconds; `0` polls |
| `Channel.depth(channel)` | `Int` | Current item count, or `-1` for an unknown handle |
| `Channel.byte_depth(channel)` | `Int` | Current queued bytes, or `-1` for an unknown handle |
| `Channel.dropped(channel)` | `Int` | Values rejected or replaced, or `-1` for an unknown handle |

Overflow policies are:

- `:reject_newest`: Keep queued values and return `Err("channel full")`.
- `:drop_oldest`: Discard the oldest value and enqueue the new one.
- `:latest_only`: Replace all queued values with the newest.

`Channel.recv` uses nanoseconds. Use `Duration.millis` or `Duration.seconds` for explicit units and overflow checks.

Each value costs eight bytes plus referenced heap data, such as runtime-constructed strings, lists, or structs. Static string literals are shared read-only data and count only the eight-byte header. Mesh copies runtime-owned data from the sender's heap to the queue and then to the receiver, so actors can share channels. `bounded_bytes` bounds the total. Any policy rejects a value larger than the byte capacity with `Err("value exceeds the channel byte capacity")`. `try_send` returns `Ok(0)` on acceptance or may return `Err("channel busy")` rather than wait for the registry lock. `recv` yields its worker until a value arrives or the timeout expires.

## Process Names and Shutdown

`Process` provides local naming, monitoring, and process shutdown:

| Function | Returns | Description |
|----------|---------|-------------|
| `Process.register(name, pid)` | `Int` | Register a local name; `0` is success and `1` is failure |
| `Process.whereis(name)` | `Pid` | Resolve a local name; PID `0` (`<0.0>`) means not found |
| `Process.monitor(pid, message)` | `Int` | Send the calling actor `message` when `pid` ends; returns the monitor's reference |
| `Process.demonitor(reference)` | `Int` | Remove a monitor; `0` is success and `1` is failure |
| `Process.install_shutdown_signals()` | `Unit` | Treat native `SIGINT` and `SIGTERM` as shutdown requests |
| `Process.shutdown_requested()` | `Bool` | Read the process-wide shutdown flag |
| `Process.request_shutdown()` | `Unit` | Set the shutdown flag programmatically |
| `Process.exit(status)` | `Unit` | Exit the native process with a status code, 0 to 255 (any other status exits with 1) |

`Process.whereis` returns an untyped `Pid` that accepts any message. If no other send or spawn provides the actor's message type, annotate its spawned PID to avoid E0079:

```mesh
actor counter() do
  receive do
    n -> println("got #{n}")
  end
end

fn main() do
  let pid :: Pid<Int> = spawn(counter)
  Process.register("counter", pid)
  send(Process.whereis("counter"), 5)
  Timer.sleep(50)
end
```

On a shutdown request, HTTP servers stop accepting connections and drain those already accepted.

Create and remove monitors from their owning actor. `Process.monitor` outside an actor fails at compile time with E0086. `Process.demonitor` returns `1` for a reference the caller does not own.

## Deterministic Random Values

`Random` uses explicit pseudo-random state for reproducible simulations, scheduling choices, and tests. It is not cryptographic.

```mesh
fn main() do
  let state = Random.seed(42)
  let (next_state, value) = Random.next_int(state, 1, 100)
  println("state=#{next_state}, value=#{value}")
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Random.seed(seed)` | `Int` | Normalize a deterministic generator state |
| `Random.next_int(state, min, max)` | `(Int, Int)` | Return `(next_state, value)` with `min <= value <= max`; panics when `min > max` |
| `Random.next_unit_ppm(state)` | `(Int, Int)` | Return `(next_state, value)` where `0 <= value < 1_000_000` |

## Next Steps

- [Type System](/docs/type-system/) -- structs, generics, traits, and deriving
- [Distributed Mesh](/docs/distributed/) -- remote actors and global process names
- [Syntax Cheatsheet](/docs/cheatsheet/) -- quick reference for all Mesh syntax
