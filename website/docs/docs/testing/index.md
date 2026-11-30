---
title: Testing
description: Write and run tests in Mesh with meshc test — assertions, grouping, mock actors, and receive expectations
---

# Testing

Mesh includes a first-class testing framework accessible via `meshc test`. Test files use the `.test.mpl` extension and can contain individual tests, grouped tests with shared setup/teardown, mock actors, and receive assertions.

Tests exercise specific inputs and runtime behavior. To establish properties
of pure code across its supported input domain, see [Laws and Proofs](/docs/laws-and-proofs/).

> **Autonomous clusters:** This page covers testing primitives. Continue with [Distributed Proof](/docs/distributed-proof/) for the repository-owned integration, chaos, soak, and performance gates.

## Running Tests

```bash
meshc test my-app
meshc test my-app/tests
meshc test my-app/tests/config.test.mpl
meshc test --quiet my-app
```

The path is optional and defaults to the current directory. It may be a
project, a directory inside one, or one `*.test.mpl` file; the project is the
nearest enclosing directory with a `mesh.toml`, and without one the run fails
with "Could not resolve a Mesh project root". `meshc test` finds every
`*.test.mpl` file under the path, skipping hidden directories and `target/`,
and runs the files in path order. Each file is compiled, at debug optimization
and together with the project's modules, into a program of its own, and run as
its own process; the tests of one file run one after another in that process.
It prints each file's results when the file finishes, then a summary across
files:

```
  ✓ arithmetic is correct
  ✓ string operations

2 passed in 0.00s

1 test file passed in 1.76s
```

Output a test prints itself comes before its `✓` or `✗` line. A failed test is
listed again under `Failures:` after the file's tests, with what failed. The
last line counts test files, and its time includes compiling them. A file that
does not compile is reported as `COMPILE ERROR: <file>` with the compiler's
diagnostics, which point at the lines of the test file as written.

Each failure is also reported on standard error as a diagnostic at its line of
the test file: `T0001` for `assert`, `T0002` for `assert_eq`, `T0003` for
`assert_ne`, `T0004` for `assert_raises`, `T0005` for `assert_receive`, and a
panic's own code, `R0001`. A test program that crashes without reporting a
failure is `T0101`. With `--json`, standard error holds only those diagnostics,
one JSON object per line, and anything else a test program writes there goes
to standard output with the test results.

The exit status is 1 when any file fails, including one that does not
compile, or when there are no test files (`T0103`), and 0 otherwise. A panic
that a passing test provokes on purpose, such as an actor it crashes, is
reported but fails nothing. Output is colored only on a terminal with
`NO_COLOR` unset.

`--quiet` prints a `.` for each passing test and an `F` for each failing one,
then the `Failures:` list and the counts.

The top-level `tests/` directory may also contain ordinary `.mpl` helper
modules imported by test files. `meshc test` includes those helpers. Normal
builds and published packages exclude the Mesh source files in that tree.
`meshpkg publish` includes any `.law` files selected by law discovery.

Mesh source discovery does not follow symbolic links. A visible symbolic link
under the requested project root is rejected instead of being used as an alias
to test-only or out-of-project source.

## Writing Tests

A test file holds `test` blocks, `describe` groups, and ordinary definitions
such as helper functions. It can import the project's modules, except its
entrypoint (`main.mpl`, or the manifest's `entrypoint`), which the runner
replaces with its own. Helper modules under `tests/` are imported by their
path, as `from Tests.Support import label` for `tests/support.mpl`. Each `test`
block defines a named test; its label must be a string literal:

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

Pick a separate Jobs namespace for each test that shares a PostgreSQL database. Pass the namespace to every enqueue and assertion. Run `Jobs.migrate(pool)` once when preparing the test database.

`Test.jobs_inspect(pool, namespace, filter)` returns matching jobs as a JSON array in insertion order. The filter accepts `queue`, `worker`, `version`, `state`, and `args`. The `args` field tests PostgreSQL JSONB containment, so nested keys can be omitted and arrays match by element containment. Inspection returns up to 20 rows by default and accepts a `limit` from 1 to 100.

`Test.assert_enqueued(pool, namespace, filter, wait_ms)` returns `Ok(())` when a match appears. `Test.refute_enqueued(pool, namespace, filter, wait_ms)` returns `Ok(())` when every poll during the window finds no match. Pass 0 to check once, or a wait of up to 60,000 milliseconds to poll committed state.

Use `Test.jobs_inspect_in`, `Test.assert_enqueued_in`, and `Test.refute_enqueued_in` with a borrowed `PgConn` inside a transaction. These helpers check once and can read the transaction's own writes. In this example the assertion succeeds before the function requests a rollback.

```mesh
fn enqueue_and_check(conn :: borrow PgConn) -> Unit!String do
  let _ = Jobs.enqueue_in(conn, "receipt-test",
    json { worker: "email", args: json { order_id: 42, locale: "en" } })?
  let _ = Test.assert_enqueued_in(conn, "receipt-test",
    json { worker: "email", version: 1, args: json { order_id: 42 } })?
  Err("roll back test data")
end
```

To test a handler without PostgreSQL, call `Test.perform_job(spec, clock_ms, handler)`. It validates the enqueue spec, constructs a fresh synthetic job identity, calls the handler in the test process, and returns the decoded worker outcome as JSON. You can use a closure. Pass `-1` for the system clock or a nonnegative epoch millisecond timestamp for a fixed clock. `Test.build_job(spec, clock_ms)` returns the synthetic context without calling the handler. The direct test helpers are available in `meshc test` and require no row or lease. The handler still runs its own code, including any effects it explicitly performs.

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

Use [`Jobs.drain`](/docs/concurrency/#run-a-bounded-drain) for persisted outcomes and lease recovery. To exercise process loss, run a compiled drain against a disposable PostgreSQL database. Wait until the handler starts, terminate the drain process, and start a replacement after the lease expires. Check the resulting attempt, effect key, and final job state on a separate connection. The repository runs this scenario with `bash scripts/verify-postgres-jobs.sh`.

## Private module test support

Place `foo.test-support.mpl` beside `foo.mpl` when a test needs a narrow bridge
to that module's private implementation. During `meshc test`, Mesh appends the
support fragment to its sibling module in the temporary test project. The
fragment can therefore call private functions and use private types without
making them public in production:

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

The basename and directory must match exactly. A test-support file contains
ordinary Mesh declarations, not `test` blocks; helpers imported by a separate
test module must be `pub`. Normal builds, package archives, generated bindings,
and the normal LSP module graph exclude `*.test-support.mpl`, while `meshc fmt`
still formats it.

Support fragments cannot target the executable entry or root `main.mpl`, which
the runner replaces with the test program. Put functions that tests need to
call in an ordinary module. Embedded proofs in application modules and test
support fragments can use lemmas declared in the original entry, including
lemmas about its native functions.

Test project source paths must be
regular files and directories; `meshc test` rejects visible symbolic links in
the project tree.

## Assertions

| Assertion | Description |
|-----------|-------------|
| Assertion | Passes when | Failure message |
|-----------|-------------|-----------------|
| `assert(expr)` | `expr`, a `Bool`, is `true` | `assert failed: <expr as written>` |
| `assert_eq(a, b)` | `a` and `b` show the same text | `assert_eq failed: <a> == <b>`, then `left:` and `right:` values |
| `assert_ne(a, b)` | `a` and `b` show different text | `assert_ne failed: <a> != <b>`, then `both sides equal:` |
| `assert_raises(fn)` | calling `fn` panics or fails an assertion | `assert_raises failed: expression did not raise` |

`assert_eq` and `assert_ne` take two values of the same type and compare them
as `"#{value}"` shows them, through `Display`, so both sides must implement it.

A failed assertion ends its test and fails it, as a runtime error (a panic,
such as `List.get` past the end or a division by zero) does; the run goes on
with the next test. A panic's message is the failure: `panicked: <message>`,
so `panic("...")` fails a test with a message of your own. Inside
`assert_raises`, a failed assertion is the raise it expects.

A failure that ends the whole process, such as a stack overflow, ends the file
without its summary, and the file counts as failed. There is no per-test
timeout: a test that never finishes stops the run. The tests of a file share
one process, so actors they spawn and names they register carry over to the
next test; only mock actors and the host fixtures below are reset between
tests.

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

Use `describe` to group related tests. The group name, a string literal, is
joined to each test's name with ` > `:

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

A failed test is marked `✗` with its group and name, followed by what failed.
Had `length` asserted `assert_eq(String.length("hello"), 4)`, the output would
read:

```
  ✗ string operations > length
    assert_eq failed: String.length("hello") == 4
      left:  5
      right: 4
```

## Setup and Teardown

`setup` and `teardown` blocks run before and after each test in a `describe`
group. Both may be written with or without the empty parentheses (`setup do`):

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

`setup` and `teardown` are scoped to the `describe` block — they do not affect tests outside of it. A `describe` may have several `setup` blocks, which run in order, and at most one `teardown`; every `setup` must come before the first test or nested `describe` of its `describe`, or the file does not compile. Values a `setup` binds are visible in each test and in `teardown`. A failing `setup` fails the test without running its body or `teardown`; after the body, `teardown` runs whether the test passed or not.

### Nested describe

A `describe` can contain another. Its tests are named with both labels, as
`outer > inner > test`; each one runs the outer `setup` blocks and then the
inner ones, so it sees the bindings of both, and afterwards the inner
`teardown` and then the outer one.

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

Libraries that use `Host.secure_store_put`, `Host.secure_store_get`, or
`Host.secure_store_delete` can install the test runner's bounded in-memory host
adapter:

```mesh
test("persists wrapped state") do
  assert(Test.install_in_memory_secure_store())
  # Call the same public library API used in production.
end
```

The adapter uses the production host-callback framing, holds at most 256
entries with keys of 1 to 4096 bytes and 1 MiB of keys and values together,
zeroizes stored values, and is cleared after each test and by each call that
installs it. The builtin is
available only through `meshc test`; ordinary builds reject it and still require
platform secure-store callbacks.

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

`Test.set_push_token` accepts an exact non-empty selector up to 4 KiB and any
token up to 1 MiB, including empty and non-UTF-8 values. A test may set up to
256 selectors, 1 MiB of tokens in all; setting a selector again replaces its
token. The callback answers only the selectors that were set (any other is
invalid input), uses the production host framing and status codes, and is
cleared and zeroized after the test. It composes with
`Test.install_in_memory_secure_store()` in either call order. Like the
secure-store adapter, it exists only in `meshc test`; ordinary builds must
register a platform callback.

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

`Test.mock_actor(fn(String) -> String)` returns a `Pid` you can send strings
to. The actor calls the function with each message, in order, and ignores what
it returns; there is no `"ok"`/`"stop"` control protocol. It keeps waiting for
messages until the test ends: Mesh tracks mock PIDs and stops them before the
next test. The function may be a closure or a named function. To check what a
mock saw, have it send to the test, as above, and use `assert_receive`.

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

A next message that does not match fails the test at once with
`assert_receive 42 received another message`; no message in time fails it with
`assert_receive 42 timed out after 500ms`. Without a timeout, it waits 100ms:

```mesh
assert_receive "done"
```

`assert_receive` is a statement of its own, written in a `test`, `setup`, or
`teardown` block; anywhere else, even in a helper function in the test file, it
is error E0077. Names its pattern binds are not available after it.

## Test a change to a retry policy

Suppose the current production policy is `status == 503 && left > 0`.
The request is to handle 429 under the same budget rule. Both statuses still
require a strictly positive budget. Every other status remains ineligible.

Keep the original arguments and return type. To import the policy in a test,
put the production function in `policy.mpl` and use
`from Policy import retry` in `main.mpl` and the test. If the policy is already
in a module, import it from there. For a private function in an ordinary
module, a sibling `.test-support.mpl` can expose a test-only wrapper.

Save the following test as `tests/budget.test.mpl`. The expected decision
comes from the request and the old budget rule.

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

Run `meshc test tests/budget.test.mpl`. Expect an assertion failure on the
original 503-only implementation. If compilation fails or the runner
discovers no tests, fix the setup before using the result.

Update the policy in `policy.mpl`.

```mesh
pub fn retry(status :: Int, left :: Int) -> Bool do
  (status == 503 || status == 429) && left > 0
end
```

Run the same test again. Check the named pass and the one passing test file.
Build and run the original program if it already exercises the policy.
For calls `(503, 1)`, `(503, 0)`, `(429, 1)`, `(429, 0)`, and
`(500, 1)`, expect `true`, `false`, `true`, `false`, and `false`
respectively.

To check that the test catches a regression, temporarily change the policy
to accept only budget 1 or remove the parentheses around the allowed
statuses. Expect a failing assertion and exit 1. Restore the policy and
rerun the test. Report the change, the named test result, and any assumptions
about the request. The sweep covers the listed budgets and HTTP statuses. Read
the recipe offline with `meshc guide testing`. To check the pure policy across
all supported inputs as well, see [Run the retry law](/docs/laws-and-proofs/#run-the-retry-law).

For recursive code and laws about inductive data, use Mesh-authored proofs.
Keep native regression tests for the executable behavior alongside the
universal properties checked by `meshc verify`. Follow the [proof guide](/docs/laws-and-proofs/#state-a-theorem-and-reuse-its-proof).

## Coverage

Coverage requests are intentionally honest today:

```bash
meshc test --coverage my-app
```

`--coverage` currently exits non-zero with an explicit unsupported message instead of returning a stub report.

## What's Next?

- [Standard Library](/docs/stdlib/) — strings, collections, files, arithmetic, crypto, and time
- [Developer Tools](/docs/tooling/) — meshc, meshpkg, formatter, REPL, LSP
- [Concurrency](/docs/concurrency/) — actors and supervision for testing async code
