# Testing behavior changes

Translate the request into expected outputs, including behavior that should
survive the change. Write a named `*.test.mpl` file in the project and keep it
with the change so the next edit runs the same regression check. Run it
before and after the edit. If the request changes a predicate, check the
boundaries on both sides.

## Run a project test

Run `meshc test .` from a project with `mesh.toml`, or select a directory or
a single `*.test.mpl` file. `meshc test` accepts `--quiet`, `--json`, and
`--no-color` (`--coverage` is rejected with `X0001`).

- Write `test("literal name") do ... end` and group related tests inside
  `describe("group") do ... end`. Inside a `describe` block, place
  `setup() do ... end` before tests and use at most one `teardown() do ... end`.
- Assertions are `assert(cond)`, `assert_eq(a, b)`, `assert_ne(a, b)`,
  `assert_raises(fn() do ... end)`, and statement-only
  `assert_receive PATTERN[, TIMEOUT_MS]` (default 100 ms). `assert_eq` and
  `assert_ne` compare values of one type via their supported rendering.
  If the type has only `Eq`, they use its ordinary equality operation without
  printing the operands.
- Built-in `Test.*` fixtures include `Test.mock_actor`, durable jobs helpers
  (`Test.jobs_inspect`, `Test.jobs_inspect_in`, `Test.assert_enqueued`,
  `Test.refute_enqueued`, `Test.assert_enqueued_in`, `Test.refute_enqueued_in`,
  `Test.build_job`, `Test.perform_job`), `Test.install_in_memory_secure_store`,
  and `Test.set_push_token`.
- Put reusable test helpers under `tests/`. The runner replaces the executable
  entrypoint, so import production code from a regular module. Tests can run
  without an executable entrypoint. The runner checks embedded proofs in the
  original entry, and lemmas from that entry remain available to proofs in test
  builds. `meshc test` rejects symlinked project sources.

Check the named test and the file count. Finding no `*.test.mpl` files is an
error (`T0103`) under `meshc test`, whereas `meshc check --tests` succeeds
silently when no test files exist. A compile error differs from an assertion
failure after the program runs. For fixture examples, use the
[testing guide](https://meshlang.dev/docs/testing/).

## Add HTTP 429 to a retry policy

Suppose the current production policy is `status == 503 && left > 0`.
The request is to handle 429 under the same budget rule. Both statuses still
require a strictly positive budget. Every other status remains ineligible.

Keep the original arguments and return type. To import the policy in a test,
put the production function in `policy.mpl` and use
`from Policy import retry` in `main.mpl` and the test. If the policy is already
in a module, import it from there. For a private function in an ordinary
module, a sibling `.test-support.mpl` can expose a test-only wrapper. A
`.test-support.mpl` file must sit beside an exact sibling `.mpl` module and
cannot target `main.mpl` or `[package].entrypoint`.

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
about the request. The sweep covers the listed budgets and HTTP statuses.

## Verify laws

When a project has `.law` files or embedded `logic do` theorems, inventory them
with `meshc verify . --list` before changing behavior. Run `meshc verify`
explicitly after the change. Use the [verification guide](verification.md) for
result laws, theorem proofs, proof values in `.mpl` files, and trusted
baselines. Continue to run named runtime tests alongside the law check.
