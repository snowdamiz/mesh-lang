---
title: Testing
description: Write and run tests in Mesh with meshc test — assertions, grouping, mock actors, and receive expectations
---

# Testing

Run `meshc test` to exercise specific inputs and runtime behavior. Files ending
in `.test.mpl` can contain tests, groups with shared setup and teardown,
mock actors, and receive assertions.

For universal properties of pure code, see
[Laws and Proofs](/docs/laws-and-proofs/). For cluster integration, chaos,
soak, and performance gates, see [Distributed Proof](/docs/distributed-proof/).

## Running Tests

```bash
meshc test my-app
meshc test my-app/tests
meshc test my-app/tests/config.test.mpl
meshc test --quiet my-app
```

The path defaults to the current directory and can identify a project,
subdirectory, or one `*.test.mpl` file. The project root is the nearest
enclosing directory containing `mesh.toml`. Without one, the run fails with
`M0001` ("Could not resolve a Mesh project root").

The runner discovers `*.test.mpl` files under the path, skips hidden
directories and `target/`, and runs files in path order. It compiles each
file with the project modules at debug optimization and runs it in a separate
process. Tests within that file run sequentially. Results appear per file,
then as a summary:

```
  ✓ arithmetic is correct
  ✓ string operations

2 passed in 0.00s

1 test file passed in 1.76s
```

A test's own output precedes its `✓` or `✗` line. Failures reappear
under `Failures:` with details. The final count is of files, and its duration
includes compilation. A compilation failure appears as `COMPILE ERROR: <file>`
with diagnostics at the original source lines.

Standard error includes diagnostics at the failing test's line:

| Code | Failure |
| --- | --- |
| `T0001` | `assert`, or `assert_eq` / `assert_ne` on an `Eq`-only type without `Display` or `Debug` |
| `T0002` | `assert_eq` |
| `T0003` | `assert_ne` |
| `T0004` | `assert_raises` |
| `T0005` | `assert_receive` |
| `R0001` | Panic |
| `T0101` | Test process crash without a reported failure |
| `T0103` | No test files |

With `--json`, standard error contains only diagnostics, one JSON object per
line. Other output from test programs goes to standard output. The exit status
is 1 if a file fails, compilation fails, or no test files are found, and 0
otherwise.
A panic deliberately provoked by a passing test is reported but does not fail
the run. Colors require a terminal and unset `NO_COLOR`.

`--quiet` prints one `.` per pass and `F` per failure, followed by failure
details and counts.

Place test helpers in ordinary `.mpl` modules under top-level `tests/`.
Normal builds and package archives exclude those Mesh sources, but publishing
includes selected `.law` files. See [publishing rules](/docs/packages/#publish-a-package).
Source paths must be regular files or directories. The runner rejects
visible symbolic links in the project tree.

## Writing Tests

A test file can contain `test` blocks, `describe` groups, and ordinary Mesh
definitions. Import project modules except the entrypoint (`main.mpl` or the
manifest's `entrypoint`), which the runner replaces. Import helpers by path,
for example `from Tests.Support import label` for `tests/support.mpl`.
Every test label must be a string literal:

```mesh
test("arithmetic is correct") do
  assert(1 + 1 == 2)
  assert_eq(10, 5 + 5)
  assert_ne(3, 4)
end

test("string operations") do
  assert(String.length("hello") == 5)
  assert_eq("hello", String.to_lower("HELLO"))
end
```

## Testing durable jobs

Use a distinct Jobs namespace per test that shares a PostgreSQL database.
Pass it to every enqueue and assertion. Run `Jobs.migrate(pool)` once when
preparing the database.

`Test.jobs_inspect(pool, namespace, filter)` returns a JSON array in insertion
order. Filters accept `queue`, `worker`, `version`, `state`, and `args`.
The `args` filter uses PostgreSQL JSONB containment. Nested keys may be
omitted and arrays match by element containment. Set `limit` from 1 to 100
rows (default 20).

`Test.assert_enqueued(pool, namespace, filter, wait_ms)` returns `Ok(())` if a
match appears. `Test.refute_enqueued(pool, namespace, filter, wait_ms)` returns
`Ok(())` if no poll finds a match. Pass 0 to check once or up to 60,000
milliseconds to poll committed state.

Inside a transaction, use `Test.jobs_inspect_in`, `Test.assert_enqueued_in`,
or `Test.refute_enqueued_in` with a borrowed `PgConn`. They check once and
can see the transaction's own writes, even before rollback:

```mesh
fn enqueue_and_check(conn :: borrow PgConn) -> Unit!String do
  let _ = Jobs.enqueue_in(conn, "receipt-test",
    json { worker: "email", args: json { order_id: 42, locale: "en" } })?
  let _ = Test.assert_enqueued_in(conn, "receipt-test",
    json { worker: "email", version: 1, args: json { order_id: 42 } })?
  Err("roll back test data")
end
```

Without PostgreSQL, use `Test.perform_job(spec, clock_ms, handler)`. It
validates the enqueue spec, creates a fresh synthetic job identity, runs the
handler in the test process, and returns its decoded outcome as JSON.
The handler can be a closure. Pass `-1` for the system clock or a nonnegative
epoch millisecond timestamp for a fixed clock. `Test.build_job(spec, clock_ms)`
returns the context without calling the handler. These `meshc test` helpers
need no database row or lease, but the handler still runs any effects in its
own code.

```mesh
test("email handler asks to snooze") do
  let spec = json { worker: "email", args: json { order_id: 42 } }
  let outcome = Test.perform_job(spec, 1000, fn(_) do
    """{"action":"snooze","delay_ms":50}"""
  end)
  case outcome do
    Ok(value) -> assert_eq(value, """{"action":"snooze","delay_ms":50}""")
    Err(error) -> panic(error)
  end
end
```

Use [`Jobs.drain`](/docs/concurrency/#run-a-bounded-drain) to test persisted
outcomes and lease recovery. For process loss, run a compiled drain against a
disposable database. Terminate it after the handler starts and replace it
after the lease expires. Check the attempt, effect key, and final job state on
a separate connection. The repository tests this with
`bash scripts/verify-postgres-jobs.sh`.

## Private module test support

Place `foo.test-support.mpl` beside `foo.mpl` to access private functions
and types without exposing them in production. The runner appends the fragment
to its sibling in the temporary test project:

```mesh
# account.mpl
fn normalized_id(raw :: String) -> String do
  String.trim(raw)
end
```

```mesh
# account.test-support.mpl
pub fn normalized_id_for_test(raw :: String) -> String do
  normalized_id(raw)
end
```

```mesh
# tests/account.test.mpl
from Account import normalized_id_for_test

test("normalizes account IDs") do
  assert(normalized_id_for_test("  alice  ") == "alice")
end
```

The basename and directory must match exactly. Support fragments contain
ordinary declarations, not `test` blocks. Helpers imported elsewhere must be
`pub`. Normal builds, archives, generated bindings, and the normal LSP module
graph exclude these fragments, but `meshc fmt` formats them.

Support fragments cannot target the executable entry or root `main.mpl`.
Put code under test in ordinary modules. Embedded proofs in these modules and
fragments may use lemmas from the original entrypoint, including lemmas about
its native functions.

## Assertions

| Assertion | Passes when | Failure message |
|-----------|-------------|-----------------|
| `assert(expr)` | `expr`, a `Bool`, is `true` | `assert failed: <expr as written>` |
| `assert_eq(a, b)` | The values compare equal as described below | `assert_eq failed: <a> == <b>`, then `left:` and `right:` values when rendered; `assert failed: <a> == <b>` otherwise |
| `assert_ne(a, b)` | The values compare unequal as described below | `assert_ne failed: <a> != <b>`, then `both sides equal:` when rendered; `assert failed: <a> != <b>` otherwise |
| `assert_raises(fn)` | calling `fn` panics or fails an assertion | `assert_raises failed: expression did not raise` |

`assert_eq` and `assert_ne` compare two values of the same type. When that
type supports `Display` or `Debug`, they compare the rendered text as before.
If it implements `Eq` but neither printing interface, they use its ordinary
equality operation instead and report a failed comparison as written without
printing the operands. The type must support one of these operations.

A failed assertion or panic ends the current test as failed. The runner
continues to the next test. Panics report `panicked: <message>`. Use `panic("...")` to fail
with a custom message. Inside `assert_raises`, a failed assertion counts as
the expected raise.

A process-level failure such as a stack overflow ends the file without a
summary and fails the file. There is no per-test timeout, so a test that
hangs stops the run. Tests in one file share actors and registered names.
Only mock actors and host fixtures reset between them.

```mesh
test("assertions") do
  assert(true)
  assert_eq(42, 40 + 2)
  assert_ne("hello", "world")
  assert_raises(fn() do
    assert(false)
  end)
end
```

## Grouping with describe

Group related tests with `describe`. Its name must be a string literal.
The runner prefixes each test name with the group name and ` > `:

```mesh
describe("string operations") do
  test("length") do
    assert(String.length("hello") == 5)
  end

  test("concat") do
    assert_eq("ab", "a" <> "b")
  end
end
```

A failing `assert_eq(String.length("hello"), 4)` in `length` would print:

```
  ✗ string operations > length
    assert_eq failed: String.length("hello") == 4
      left:  5
      right: 4
```

## Setup and Teardown

Within a `describe`, `setup` runs before and `teardown` after each test.
Both accept empty parentheses or none (`setup do`):

```mesh
describe("counter") do
  setup() do
    assert(true)   # runs before each test in this describe
  end

  teardown() do
    assert(true)   # runs after each test in this describe
  end

  test("increments") do
    assert_eq(1, 0 + 1)
  end
end
```

These hooks affect only the group's tests. Declare all `setup` blocks before
the first test or nested group, or compilation fails. Setup blocks run in
order and their bindings are visible to tests and the single allowed
`teardown`. A failed setup fails the test and skips its body and teardown. After the body,
teardown runs even if the test failed.

### Nested describe

Nested names use `outer > inner > test`. Setup runs outer to inner, and
tests see both scopes' bindings. Teardown runs inner to outer:

```mesh
describe("accounts") do
  setup do
    let owner = "ada"
  end

  describe("with a balance") do
    setup do
      let balance = 10
    end

    test("belongs to its owner") do
      assert_eq(owner, "ada")
      assert_eq(balance, 10)
    end
  end
end
```

## In-memory secure store

For libraries using `Host.secure_store_put`, `Host.secure_store_get`, or
`Host.secure_store_delete`, install a bounded in-memory adapter:

```mesh
test("persists wrapped state") do
  assert(Test.install_in_memory_secure_store())
  # Call the same public library API used in production.
end
```

The adapter uses production [host-callback framing](/docs/library-builds/#secure-store-format).
It holds up to 256 entries, with keys of 1 to 4096 bytes and a total of
1 MiB of keys and values. It zeroizes stored values and clears on each
installation and after each test. Only `meshc test` allows this builtin.
Ordinary builds reject it and require platform secure-store callbacks.

## Push token fixture

Tests can provide the binary token returned by the production push callback:

```mesh
test("reads the platform push token") do
  let selector = Bytes.from_utf8("expo/raw/v1")
  let token = Bytes.from_utf8("ExponentPushToken[test]")
  assert(Test.set_push_token(selector, token))
  case Host.push_get_token(selector) do
    Ok(actual) -> assert(Bytes.secure_equals(actual, token))
    Err(_) -> assert(false)
  end
end
```

`Test.set_push_token` accepts an exact non-empty selector up to 4 KiB and a
token up to 1 MiB, including empty and non-UTF-8 tokens. Up to 256 selectors
and 1 MiB of tokens are allowed per test. Setting a selector twice replaces
its token. Unset selectors return invalid input. The callback uses production
framing and status codes and clears and zeroizes tokens after the test.
It works with `Test.install_in_memory_secure_store()` in either call order.
Only `meshc test` provides this fixture. Ordinary builds require platform
callbacks.

## Mock Actors

Use `Test.mock_actor` to spawn a lightweight actor owned by the current test:

```mesh
test("mock actor receives messages") do
  let me = self()
  let mock = Test.mock_actor(fn message do
    send(me, "got " <> message)
    "handled"
  end)
  send(mock, "hello")
  assert_receive "got hello", 500
end
```

`Test.mock_actor(fn(String) -> String)` returns a `Pid` that receives strings.
The actor invokes the closure or named function for each message in order and
ignores its return value. There is no `"ok"` or `"stop"` protocol. Mesh tracks
mock PIDs and stops them before the next test. Have the mock send observations
to the test, as above, and check them with `assert_receive`.

## assert_receive

`assert_receive PATTERN, TIMEOUT_MS` waits up to the timeout for the test's
next message and checks it against the pattern:

```mesh
test("receive a message") do
  let me = self()
  send(me, 42)
  assert_receive 42, 500
end
```

A mismatch fails immediately with `assert_receive 42 received another message`.
No message in time fails with `assert_receive 42 timed out after 500ms`.
The default timeout is 100 ms:

```mesh
assert_receive "done"
```

`assert_receive` is a statement allowed only inside `test`, `setup`, or
`teardown` blocks. Elsewhere, including test helpers, it is error E0077.
Pattern bindings are not visible afterward.

## Test a change to a retry policy

Suppose the policy `status == 503 && left > 0` must also accept 429.
Both statuses still require a positive budget. Reject every other status.

Keep the original signature. Move the policy to `policy.mpl` if it is in
the entrypoint, then use `from Policy import retry` in the application and
test. For private functions in ordinary modules, use a
[test-only wrapper](#private-module-test-support).

Save this regression test as `tests/budget.test.mpl`:

```mesh
from Policy import retry

test("retry eligibility across HTTP statuses and remaining budgets") do
  for status in 100..600 do
    let eligible = case status do
      429 -> true
      503 -> true
      _ -> false
    end
    for left in [-1, 0, 1, 2, 8] do
      assert_eq(retry(status, left), eligible && left > 0)
    end
  end
end
```

Run `meshc test tests/budget.test.mpl`. The old policy must fail an assertion,
not fail to compile or find no tests. Fix the setup first if necessary.

Update `policy.mpl`:

```mesh
pub fn retry(status :: Int, left :: Int) -> Bool do
  (status == 503 || status == 429) && left > 0
end
```

Rerun the test and check the named pass and one passing test file. Build and
run the original program if it exercises the policy. Calls `(503, 1)`,
`(503, 0)`, `(429, 1)`, `(429, 0)`, and `(500, 1)` should return
`true`, `false`, `true`, `false`, and `false`, respectively.

To check that the test catches regressions, temporarily make the policy
accept only budget 1 or remove the parentheses around the allowed statuses.
Expect an assertion failure and exit 1. Restore the policy and rerun. Report
the change, named result, and
assumptions. The sweep covers only the listed budgets and HTTP statuses.
Read the recipe offline with `meshc guide testing`.

For all supported inputs, [run the retry law](/docs/laws-and-proofs/#run-the-retry-law).
For recursive functions and inductive data, use
[Mesh-authored proofs](/docs/laws-and-proofs/#state-a-theorem-and-reuse-its-proof).
Keep executable regression tests alongside the universal properties checked
with `meshc verify`.

## Coverage

Mesh does not collect test coverage. `meshc test --coverage` exits with an error.

## What's Next?

- [Standard Library](/docs/stdlib/) — strings, collections, files, arithmetic, crypto, and time
- [Developer Tools](/docs/tooling/) — meshc, meshpkg, formatter, REPL, LSP
- [Concurrency](/docs/concurrency/) — actors and supervision for testing async code
