# Bind parser M17 fixture

These are the unchanged parser and its record dependency sources from Bind
`0805ff1e9771f6c47721debf060da546c3426852` (`lib/parser` and
`lib/record`). The two actual pending law files, from
`lib/parser/laws-pending`, are intentionally unchanged.

The original `unix_integer.law` omits the explicit dependency-owned
`JsonValue` selection. The combined fixture adds only that context header
at test runtime: the law body and exact private `int_value` remain unchanged.
Both the recursive external nominal layout and the private helper's checked
identity must pass admission before the genuine proof-model refusal. Removing
either selection is a binding failure. The separate context-only semantic
probe remains a regression for dependency ownership, not a surrogate
`unix_integer` obligation. The original `seconds_milliseconds.law`
exercises the helper-only boundary on the full package.

## T2.1.3 lexer source/MIR observation

`pending/hex-end.law` is byte-for-byte from Bind
`9863a4b1356405295281b54eaefc246dfb7bf973:lib/parser/law-candidates-t213/hex-end.law`.
`pending/number_end.law` is the unchanged same-module control from
`2808d0af50f51790d4e0a0f396e3d0a66fbff27a:lib/parser/laws-pending/number_end.law`.
The 13 reused parser and record source/manifest files were independently
compared byte-for-byte with both snapshots and Bind main
`6702d30f10f39014f7547b8ec40b20c00d17d39c`. The two laws are not placed in an
active law root. The tests bind them directly under their original law paths
and pin the actual source hashes and requirement digests.

The independently authenticated [Bind diagnostic run 46961884591](https://github.com/snowdamiz/bind/actions/runs/46961884591)
(attempt 1, Mesh `ebd49fece6a0d000604eb2c4c7e4b1b20c587469`) bound all 13
individual law targets and reported V0003 in all four verification modes for
each. Both targets here reported the checked `ScanInput.bytes : List<Int>`
model limitation; no proof was emitted or replayed. This source-only stage
has not run the new Rust tests. It does not change that actual receipt.

The tests observe checked source and lowered MIR, not an executable proof
model. `raw : Bytes` and `bytes : List<Int>` occupy different fields even
though both use `Ptr`. The `List.get` builtin in MIR has a uniform pointer
return slot; its checked result for these call sites is `Int`. Native codegen
uses the `(ptr, i64) -> i64` runtime ABI (`intrinsics.rs` and `runtime_word_as`
in `codegen/expr.rs`). This is not total indexing semantics. The runtime
(`mesh-rt/src/collections/list.rs`, `mesh_list_get`) panics unless the evaluated
index lies in `0 <= index < logical list length`, for owned lists and views.
For example, a public `ScanInput` with `size = 2` and an empty `bytes` list
satisfies the size-only check for `at = 0, limit = 2` but cannot index at 0.
The archived comments about coherent input and bounded offsets are not a
bound law premise; both requirements have no checked premise or authored
proof. Actual indexing definedness, source coherence, `Bytes`, cross-module
nominal proof support, String/Result, offset loops, and authored proof
remain separate frontiers. No production refusal was removed.
