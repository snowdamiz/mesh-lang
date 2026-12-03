# Adjacent native proof publication deadline

## Exact review response

Direct parent `c50044346d48447939b731354e3ee93ebdea241f`, tree
`51519abed54f5c134a07da020ba1eb693486d13b`, was rejected by independent
protected source review solely for its adjacent publication boundary:
the deadline could expire during file staging, followed by publication
and a post-publication V0203. The terminal review is retained as
`target/m17-adjacent-native-issuance-receipt/protected-review-terminal.json`,
SHA256 `e267deecacb68f1bca546e1865383c5e10e4f821628023bb4c5478f4ab152842`.
The reviewer found no mathematical soundness, original DAG, source
authority, eligibility, two-validator, reference or historical-control
defect. Its exact source and receipts remain on immutable local refs.

The last actually qualified ancestor is still
`1c881be9599eda4428b63a2e4f62255a94748a5d` (47051639501, 15/1).
The rejected parent and this successor have not run the staged compiler
or CLI controls. This is a narrow publication-consistency correction,
not a change in proof acceptance.

## Commit boundary

- Move the common content-addressed writer's existing staging and
  no-clobber publication bodies into one dependency-light module.
  The legacy writer still executes exactly those operations in order;
  its caller retains the old direct scalar post-export deadline check.
  Other artifact writers and their deadline semantics are unchanged.
- For ordinary adjacent export, canonical checked encoding and staging
  complete under the same existing native deadline. The staged temporary
  file owns its cleanup. Check the deadline immediately before the
  existing no-clobber publication operation. An already expired
  attempt yields the same V0203 and drops the staged file.
- Publication is the final per-law successful commit point; do not
  report timeout afterwards for newly published checked evidence.
  Already-existing identical or differing files are never removed or
  overwritten, and no-clobber comparison is unchanged. A refused staged
  attempt can leave an empty parent directory but no new proof.
- This is a phase-boundary deadline, not an OS-enforced preemptive
  deadline in the middle of an atomic filesystem operation. No new
  time allowance, proof search, proof acceptance or hard containment
  claim. A multi-law command can still fail for another law after a
  previously successful law's proof was emitted, as before.

The new module is the actual production writer, not a parallel model.
Two deterministic tests use a deadline sampled at the publication call
after full staging, with no sleeps:
`adjacent_deadline_expired_after_staging_never_publishes_or_removes_existing`
checks absent target, staged-file cleanup and unchanged identical or
differing existing target;
`adjacent_publication_and_legacy_writer_share_exact_no_clobber_semantics`
checks success before deadline, idempotent identical bytes, differing
target refusal and exact common legacy writer behavior.

## Actual bounded local checks

`target/m17-adjacent-publication-deadline-receipt/` holds the exact
commands, exits and logs. A tiny Rust 1.100.0 test harness imports the
actual production writer module by path, using existing cached locked
`tempfile 3.24.0` and `sha2 0.10.9` libraries. It compiles and runs the
two exact module tests without compiling the compiler or LLVM. This is
actual writer execution with inert bytes, not proof or compiler CLI
execution. The same test source also runs in future compiler unit suites.

A scratch negative harness differs only by removing the newly required
deadline branch. Its deterministic expired-after-staging test fails,
exit 101. This is a discriminating inert missing-gate control, not a
claim of executing the rejected parent's whole compiler.

| Receipt | Actual result | SHA256 |
|---|---|---|
| writer-command.txt | exact rustc harness command | 7bdbacd35a1330238c1f15532d99e2c14029dc5f6594b49208ff90bed573a83f |
| writer-build.log | exit 0 | e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 |
| writer-tests.log | 2 passed, 0 failed | 8f176b042d2426437e93091848b6733710a3972d521c79d6eeb6c8f70b17b021 |
| writer-negative-tests.log | 1 intended failure, exit 101 | 0410d0ba579634037477d8fef5989cb322b946e4706fcb91f2d73b5b61b03ba5 |
| writer_missing_gate.rs | exact scratch negative source | 294b4699b6c2b4a8f02744501f9ca253ff557d964a1536c6c97b20893209b71d |
| diagnostics.log | 20 passed, active emitters and witnesses | 08320e97751ce2c64a6efa9bc3832e91eba97f7fa37f207fd291dc28ef62c3de |
| fmt-check.log | full formatting exit 0 | e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 |
| metadata.json | locked offline no-deps metadata exit 0 | 5fc6349ede79fd6c843fb6e5cd7c2d8a1990a57108e8db952717e5bfac02d10f |
| source-preservation.txt | old writer body and test/source comparisons | 63424cbea25132c1f73fc6c2eef74dbd3d95143b24773989f49665ee23bd9100 |

Disk remained above 12 GiB before local batches. The prior actual local
adjacent6, legacy59, checkpoint7 and diagnostic20 receipts remain
historical for the unchanged core/compiler test sources; core wire and
calculus are byte-identical. The three ordinary CLI controls are exactly
unchanged from the rejected parent, as are all authentic assess controls,
reference ordinary V0203 scope, fixtures, workflows and old law identity.

Fresh protected review and actual ordinary compiler/CLI qualification
remain required. No authentic issued bytes or full compiler results are
claimed here. No remote action, heavy compiler build, consumer, PR, Bind
change, law or pin promotion. #39 first; no new queue slot.
