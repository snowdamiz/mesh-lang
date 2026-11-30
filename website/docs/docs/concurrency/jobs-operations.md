# Operate durable Jobs

## Pick the scope of a queue change

1. Check `Jobs.status(runner)` in its owning process. The `runner_id` is
   stable there. Restarts issue new local handles and may reuse numbers.
2. To pause a local queue, use
   `Jobs.local_control(runner, json { action: "pause", queue: "default" })`.
   To drain and remove it from local dispatch, use `stop`. Other queues continue.
3. Check the queue's `drained` flag for outstanding local claims or attempts.
   Wait for `stopped`.
   At the end of `grace_ms`, the runner terminates remaining handlers and
   settles their attempts as failures under the current leases.
   It releases late pending claims if it can confirm they never started.
   Lease recovery handles uncertain claims.
4. For database-wide changes, use `Jobs.control` with `pause`, `scale`, or
   `pause_namespace`. Existing claims can still run, renew, and settle.
   `resume_namespace` preserves queue states and limits. After an uncertain
   response, check `namespace_status` on the writable primary before retrying.

See [queue controls](/docs/concurrency/#inspect-and-operate-queues) for action
fields and status. Both local and database limits apply. Scale-down leaves
existing attempts running. Database queue and namespace settings survive
process and node loss; local settings reset from runner config.

During a rolling upgrade, run the new binary's `Jobs.migrate` before using
namespace controls. The installed claim fence survives an older owner
migration. Older runners may log a claim error in `last_error` while paused.
They roll back without consuming an attempt and retry at the next poll.
The error may remain visible after resumption.

## Investigate a job that did not start

1. On the primary, check `namespace_status` and `inspect_queue` for an
   active queue with positive concurrency and room for another attempt.
   Check local runner status and confirm that the runner accepts the job's
   worker version.
2. Use `search` for summaries or `get` with the operator role for payload
   and error history. Compare `scheduled_at_ms` with the primary's clock.
   Use `run_now` to make a scheduled or retryable job due.
3. If a wakeup is missed, wait for a fallback poll. Polling is the default.
   Busy connections and locked jobs can delay claims. Check `last_error`,
   PostgreSQL locks, pool capacity, and database connectivity before
   restarting workers.

## Recover after a database outage or failover

1. Fence the old primary. Verify that the promoted primary is writable,
   contains the commits your recovery policy requires, and has a correct clock
   before you use lease or schedule timestamps.
2. Restore connections. Use `get` to check an executing job's lease on the
   promoted primary. If expired, let recovery settle it under the stored
   attempt budget. A committed cancellation takes precedence.
3. For a lost enqueue response, replay the same spec and `request_key`.
   Prune and delete preserve receipts, so a replay can return the original ID
   even after the job row is gone.
4. For an uncertain external effect, check the downstream system by
   `effect_key`. Automatic retries and `run_now` preserve it; an operator
   retry of a terminal job starts a new run with a new key.

## Opt in to set-based enqueue on PostgreSQL 17

Set `MESH_JOBS_SET_BASED_ENQUEUE=1` in the producer environment to opt
`Jobs.enqueue` and `Jobs.enqueue_in` into set-based batch writes.
The ordered scalar writer is the default.

1. Run `Jobs.migrate` as the Jobs owner. PostgreSQL 17 adds
   `mesh_jobs.enqueue_batch_v1` and `mesh_jobs.enqueue_batch_layout_v1`.
   Other versions retain the ordered writer.
2. For scoped producers, reapply the
   [current Jobs role grants](https://github.com/snowdamiz/mesh-lang/blob/main/scripts/fixtures/jobs-role-grants.sql).
   Only producers receive `EXECUTE` on both functions.
3. Restart the producer with the setting. Older binaries can keep writing
   to the same namespace.

A batch of 16–128 independent specs uses one set-based statement under
READ COMMITTED with the Jobs schema layout installed by `Jobs.migrate`.
Each job retains its database clock, generated ID, position, and receipt,
in input order. All other enqueues use the ordered writer, including:

- Single specs and batches of fewer than 16.
- Specs with `unique` or `replace`.
- Existing or repeated request keys.
- REPEATABLE READ or SERIALIZABLE transactions.
- Migrations holding the Jobs schema lock.
- Added triggers, rules, or row-security policies.
- Changed column compression, or changed column storage other than
  `EXTERNAL` on `mesh_jobs.jobs.args`.

The writer chooses before sending any write. A transport, PostgreSQL, or
reply error rolls back to the enqueue savepoint and returns an error. It
never retries the batch with the ordered writer. A lost COMMIT reply leaves
the result unknown. Replay the same request keys for committed receipts.

Session settings such as `SET LOCAL default_toast_compression = 'lz4'`
do not affect writer choice. See [Store large job arguments](/docs/concurrency/#store-large-job-arguments)
for LZ4 and `EXTERNAL`. `SET COMPRESSION` on any Jobs column and other
storage changes select the ordered writer until the owner restores the
default. See the [proof notes](https://github.com/snowdamiz/mesh-lang/blob/main/proof/jobs-set-based-enqueue/README.md).

## Try enqueue, retry, drain, and lease recovery

On macOS or Linux, export `DATABASE_URL` for an empty, disposable PostgreSQL
database. Install `meshc`, `psql`, and `jq`. Run these commands in Bash:

```bash
set -euo pipefail
meshc init jobs_demo
cd jobs_demo
```

Replace `main.mpl` with this application. Each drain runs at most one
attempt. The retry job requests a retry once. The recovery job waits on attempt 1
when `HOLD_JOB=1`.

```mesh
fn handle_job(job :: String) -> String do
  let kind = Json.get_nested(job, "args", "kind")
  let first = Json.get(job, "attempt") == "1"
  if kind == "retry" && first do
    return Json.encode(json { action: "retry_after", delay_ms: 60000, reason: "try again" })
  end
  if kind == "recovery" && first && Env.get("HOLD_JOB", "") == "1" do
    IO.eprintln("handler started")
    Timer.sleep(30000)
  end
  Json.encode(json { action: "complete" })
end

fn run(pool :: PoolHandle, action :: String, value :: String) -> String!String do
  case action do
    "migrate" ->
      let _ = Jobs.migrate(pool)?
      Ok("migrated")
    "enqueue" -> Jobs.enqueue(pool, "jobs-demo",
      json { worker: "demo", args: json { kind: value }, request_key: value,
        max_attempts: 2, backoff_base_ms: 0 })
    "drain" -> Jobs.drain(pool,
      """{"namespace":"jobs-demo","queues":{"default":1},"workers":[{"worker":"demo","version":1}],"lease_ms":1500}""",
      handle_job, json { max_jobs: 1, recursive: false, on_error: "stop" })
    "get" | "run_now" | "retry" -> Jobs.control(pool, "jobs-demo",
      json { action: action, id: value })
    _ -> Err("expected migrate, enqueue, drain, get, run_now, or retry")
  end
end

fn main() do
  let args = Env.args()
  let action = List.get(args, 1)
  let value = if List.length(args) > 2 do List.get(args, 2) else "" end
  case Pool.open(Env.get("DATABASE_URL", ""), 1, 2, 5000) do
    Ok(pool) ->
      let result = run(pool, action, value)
      Pool.close(pool)
      case result do
        Ok(output) -> println(output)
        Err(error) -> panic(error)
      end
    Err(error) -> panic(error)
  end
end
```

Build, migrate, and enqueue. Replay the same request key and spec to check
that the receipt matches, then drain once to record a retryable outcome. `run_now` skips the retry delay. The next drain
completes attempt 2 with the same effect key.

```bash
meshc build . --output jobs_demo
./jobs_demo migrate
receipt=$(./jobs_demo enqueue retry)
id=$(jq -er '.id' <<<"$receipt")
key=$(jq -er '.effect_key' <<<"$receipt")
test "$receipt" = "$(./jobs_demo enqueue retry)"
printf '%s\n' "$receipt"
printf 'Request-key replay returned the original receipt.\n'
printf '%s\n' "$receipt" | jq -e '.inserted and .state == "available"'
./jobs_demo drain | jq -ce 'select(.claimed == 1 and .outcomes.retryable == 1
  and .stop_reason == "job_error")'
./jobs_demo get "$id" | jq -ce --arg key "$key" \
  'select(.state == "retryable" and .attempt == 1 and .effect_key == $key
    and .scheduled_at_ms == .errors[0].at_ms + 60000)'
./jobs_demo run_now "$id" | jq -ce --arg key "$key" \
  'select(.state == "available" and .attempt == 1 and .effect_key == $key)'
./jobs_demo drain | jq -ce 'select(.claimed == 1 and .outcomes.completed == 1)'
./jobs_demo get "$id" | jq -ce --arg key "$key" \
  'select(.state == "completed" and .attempt == 2 and .effect_key == $key)'
```

Simulate a crash with `HOLD_JOB=1`. Wait for the handler to start, then kill the drain.
Read the claim from a separate connection and wait for its lease to expire
on the database clock. The replacement drain recovers and completes attempt 2.

```bash
receipt=$(./jobs_demo enqueue recovery)
id=$(jq -er '.id' <<<"$receipt")
key=$(jq -er '.effect_key' <<<"$receipt")
HOLD_JOB=1 ./jobs_demo drain > interrupted.out 2> interrupted.err &
drain_pid=$!
for ((i = 0; i < 100; i++)); do
  if grep -q '^handler started$' interrupted.err; then break; fi
  sleep 0.1
done
kill -KILL "$drain_pid"
wait "$drain_pid" || test "$?" -eq 137
grep '^handler started$' interrupted.err
executing=$(./jobs_demo get "$id")
printf '%s\n' "$executing"
lease=$(jq -er 'select(.state == "executing" and .attempt == 1) | .lease_expires_at_ms' <<<"$executing")
psql -XqAt -v ON_ERROR_STOP=1 -v lease="$lease" "$DATABASE_URL" <<'SQL'
SELECT pg_sleep(greatest(0, :lease - mesh_jobs.now_ms() + 1) / 1000.0);
SQL
./jobs_demo drain | jq -ce 'select(.recovered == 1 and .claimed == 1 and .outcomes.completed == 1)'
./jobs_demo get "$id" | jq -ce --arg key "$key" \
  'select(.state == "completed" and .attempt == 2 and .effect_key == $key
    and .errors[0].reason == "lease expired")'
```

Retry the completed job as an operator. It keeps its ID, resets attempts,
and gets a new effect key. Drain the new run:

```bash
restarted=$(./jobs_demo retry "$id")
printf '%s\n' "$restarted" | jq -ce --arg id "$id" --arg key "$key" \
  'select(.id == $id and .state == "available" and .attempt == 0 and .effect_key != $key)'
new_key=$(jq -er '.effect_key' <<<"$restarted")
./jobs_demo drain | jq -ce 'select(.claimed == 1 and .outcomes.completed == 1)'
./jobs_demo get "$id" | jq -ce --arg key "$new_key" \
  'select(.state == "completed" and .attempt == 1 and .effect_key == $key)'
```

## Set maintenance limits

Set these keys in the `Jobs.start` config. The first eligible pass runs at
startup. Intervals begin at the end of each pass.

| Key | Default | Range or condition |
| --- | --- | --- |
| `recovery_interval_ms` | `poll_ms` clamped to 100–1,000 ms, or 10–1,000 ms in drain mode | 1–60,000 ms |
| `recovery_page_size` | 64 | 1–1,000 expired leases and up to the same number of due rows per pass |
| `cron_interval_ms` | 1,000 ms | 1–30,000 ms. Set 0 to disable cron on this runner |
| `cron_page_size` | 64 | 1–128 occurrences per tick |
| `cron_schedule_page_size` | 128 | 1–128 candidate schedules per tick |
| `prune_interval_ms` | 60,000 ms | 1–86,400,000 ms |
| `prune_page_size` | 1,000 | 1–1,000 terminal rows per pass |
| `prune_max_age_ms` | Pruning disabled | 0–365 days in milliseconds to enable pruning |

Keep a cron runner available for scheduled namespaces. Each page commits
enqueues with its cursor changes. After connection loss, the next owner
retries uncommitted pages or resumes from the committed cursor. See
[Recurring jobs](/docs/concurrency/#recurring-jobs) for activation and misfire rules.

Use `delete_all` for filtered terminal-row cleanup or `prune` for age-based
cleanup. Both skip locked rows, limit rows changed per call, and preserve
request receipts, which have separate retention. Repeat if more rows remain.

## Reindex one Jobs index

Use a dedicated admin connection to the writable primary, configured through
libpq (for example, `PGSERVICE`). Connect as the table owner or, on PostgreSQL
17+, a role with `USAGE` on `mesh_jobs` and `MAINTAIN` on the indexed table.
Ordinary workers and operators need no reindex authority.

```sh
PGSERVICE=jobs_index_admin bash scripts/jobs-reindex.sh mesh_jobs_ready 30000
```

The script accepts one allowlisted Jobs or cron index. Its timeout defaults
to 30 seconds (maximum 300), with a two-second lock timeout. A session
advisory lock rejects concurrent invocations against the same database.
Watch `pg_stat_progress_create_index` and settlement progress from another
connection. After failure, inspect `pg_index.indisvalid` and table indexes
before retrying. PostgreSQL can leave invalid indexes with a `_ccnew` or `_ccold` suffix.

## Assign database roles

1. Make the migrator the Jobs object owner. To revoke default execution
   access on future functions, run
   `ALTER DEFAULT PRIVILEGES REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC` as
   the migrator before running `Jobs.migrate`.
2. After migrating, apply grants as the object owner. Grant producer access
   to application tables separately. Worker grants include `claim_drain_v1`
   for single-claim runners and bounded `Jobs.drain`. [Jobs grants](https://github.com/snowdamiz/mesh-lang/blob/main/scripts/fixtures/jobs-role-grants.sql)

   ```sh
   psql -X -v ON_ERROR_STOP=1 -v producer=app_producer -v worker=app_worker \
     -v operator=app_operator -v inspector=app_inspector \
     -f scripts/fixtures/jobs-role-grants.sql
   ```
3. Use `cron_interval_ms: 0` for a worker that only claims and settles.
   For a cron worker, grant producer authority for transactional enqueue,
   `SELECT, INSERT, UPDATE` on `mesh_jobs.cron_activation`, and
   `SELECT` and `UPDATE (cursor_minute, reboot_epoch)` on
   `mesh_jobs.cron_schedules`. Grant `DELETE` on `mesh_jobs.jobs` to a
   worker that prunes.
4. Give inspectors access to `search`, `inspect_queue`, and
   `namespace_status`. The summary views exclude arguments, metadata, tags,
   errors, and lease tokens. Producer and worker grants include the underlying
   SQL privileges used by invoker functions and row locks. Use these roles in
   a trusted application database.

Run the disposable fresh and upgrade role proof in a checkout containing
pinned main revision `7c162056`:

```sh
env -u MESH_TEST_DATABASE_URL -u MESH_JOBS_TEST_PG_URL \
  bash scripts/verify-postgres-jobs.sh --j6-roles
```
