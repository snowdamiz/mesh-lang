# Experimental scalar differential checks

**Status:** focused numerical/compiler correctness evidence for the native
scalar model during M4 development. These checks are not the full law corpus,
a formal soundness proof, an independent verifier release verdict, or a gate
for switching the default backend.

The integration test
[`scalar_reference.rs`](../../compiler/mesh-verify-core/tests/scalar_reference.rs)
constructs fixed, typed Bool and signed 64-bit Int obligations using the public
`mesh-verify-core` scalar API. Its expected equivalence statuses are
mathematical judgments over Boolean logic and arithmetic modulo 2^64, with
signed order on the resulting words. Each case also has explicit numerical
result pairs for representative inputs, including both signed endpoints.
The Boolean-only cases enumerate all four inputs.

## Checks

- The ordinary test evaluates every fixed result pair with `Model::evaluate`,
  calls `scalar_decision::decide` on each full input domain, and compares the
  result with the expected status. It independently rechecks every returned
  equivalence certificate with `scalar_certificate::check`. For a native
  disagreement, it evaluates the returned input with `Model::evaluate` and
  requires unequal results matching the decision's reported values.
- The explicitly ignored reference test requires Z3 **4.15.7**, checks the
  executable version, and separately renders the same scalar DAG into standard
  SMT-LIB (`QF_BV` with `(_ BitVec 64)` and Bool). It first checks each fixed
  numerical result pair by asking whether either declared result can differ
  under the fixed input; the answer must be `unsat`. Then it asks whether
  the two expressions can differ with unrestricted inputs. The expected
  result is `unsat` for equivalence and `sat` for disagreement.
- On a reference disagreement, Z3's reported input and both result values
  are decoded as typed Boolean values or full-width bitvectors (signed
  interpretation for Int). `Model::evaluate` must reproduce both values and
  they must differ. The native and reference witnesses need not be identical.
- Unexpected decisions, unknown results, process errors, malformed reference
  answers, resource-limit errors and unequal concrete expectations fail the
  test. The ordinary lane has no Z3 dependency.

## Fixed coverage

| Family | Universal obligations | Equivalent | Different | Concrete result pairs |
| --- | ---: | ---: | ---: | ---: |
| Wrapping addition and subtraction (inverse, commutation, subtract-one, subtraction as addition) | 4 | 4 | 0 | 12 |
| Constant multiplication (2, 3, -1, and doubling versus signed order) | 4 | 3 | 1 | 18 |
| Successor/predecessor signed order at the endpoints | 3 | 2 | 1 | 8 |
| Signed comparisons (less, less-equal, greater, greater-equal) and inclusive signed bounds | 5 | 5 | 0 | 15 |
| Conditional wrapping magnitude and conditional increment | 2 | 2 | 0 | 7 |
| Boolean conditional and equality versus disjunction | 2 | 1 | 1 | 8 |
| **Total** | **20** | **17** | **3** | **68** |

Examples include `MAX + 1 = MIN`, `MIN - 1 = MAX`,
`MIN * -1 = MIN`, and `MIN * 2 = 0` under wrapping arithmetic.
A successor is greater than its original signed value except at MAX;
a predecessor is smaller except at MIN. The conditional magnitude of
MIN is still MIN, not a positive mathematical integer.

This is a deliberately finite, hand-authored suite of ordinary equations and
non-equations (no generated expression corpus). The universal decisions concern
the entire input domain of each stated expression, not only the concrete
samples. They do not cover every admitted expression, the compiler's
source/MIR extraction, symbolic-by-symbolic multiplication, the complete
existing scalar law corpus, or performance on general workloads.

## Reproduce

From the repository root, run the ordinary integration test without a
reference tool:

```sh
cargo test --locked -p mesh-verify-core --test scalar_reference fixed_scalar_examples -- --nocapture
```

Run the optional reference lane explicitly, with an installed executable of
the pinned version (`MESH_VERIFY_Z3` defaults to `z3` on PATH):

```sh
MESH_VERIFY_Z3=/path/to/z3 cargo test --locked -p mesh-verify-core --test scalar_reference pinned_z3_fixed_scalar_reference -- --ignored --nocapture
```

Each fixed reference case uses Z3's `-T:15` process time limit; the usual
native circuit, search and certificate limits are unchanged. Neither timeout
nor native resource exhaustion is counted as equivalence or disagreement.

## Focused execution receipt

Executed on 2026-11-30, on the shared experimental checkout based on
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9` with ongoing uncommitted
changes. Used the parent's existing Cargo cache and core target directory
with `--offline --locked`, the unoptimized test profile, and the supplied
Z3 binary reporting `Z3 version 4.15.7 - 64 bit`.

| Focused command (test filter) | Result | Test-reported elapsed time |
| --- | --- | ---: |
| `fixed_scalar_examples -- --nocapture` | 1 passed | 1.90 s |
| `pinned_z3_fixed_scalar_reference -- --ignored --nocapture` | 1 passed | 2.55 s |

Both executions covered all 20 obligations and 68 numerical pairs.
The reference execution produced 17 unsatisfiable disagreement queries and
three satisfiable disagreement queries, agreeing with every native decision;
all 68 fixed-result reference queries were unsatisfiable. All 17 equivalence
certificates were rechecked and all three native and three reference
disagreement witnesses were evaluated successfully in the reference run.
No native resource limit or Z3 timeout was observed in these fixed cases.

These are observed focused test results, not timings for the whole repository
or a reproducible benchmark. The parent workstream owns the authoritative
workspace and proof gates, the existing law corpus comparison, and cleanup
of its shared test/build directories.
