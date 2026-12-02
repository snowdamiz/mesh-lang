# Historical simple matcher proof obligations (D20 / M17)

The active result laws exercise the two scalar comparisons actually called
by the recovered trie. The representation, matching rules and timed workload
are unchanged; only the comparisons are named for verification. Existing
compiled regressions are retained, with direct comparison boundary coverage.

The pinned compiler is not present on the recovery host. No law verdict
(including a claim that an individual law was rejected as unsupported) or Mesh
test pass is asserted here. The documented automatic result-law model is
scalar Int/Bool; the remaining obligations involve strings, recursive sums,
maps, lists, and matching recursion. They are tracked by
[Bind M17 issue #41](https://github.com/snowdamiz/bind/issues/41).
`selection.law` is a concrete pending statement on the actual `prefer` function.
Qualify it and the following obligations with the pinned compiler/proof tools;
only checker-qualified laws belong in the active root.

| Actual functions | Required law/theorem on valid inputs |
| --- | --- |
| `empty_trie`, `insert`, `insert_wildcard`, `add_template` | The initial tree matches nothing. Insertion preserves other paths, records the literal count of the inserted template, and stores the smaller ID at an equivalent terminal. Earlier immutable snapshots retain their matches. |
| `tokenize`, `collect_tokens` | For the historical delimiter set, return the ordered maximal nonempty runs and their source start/stop offsets, unchanged text between boundaries. |
| `bind_field`, `walk_int`, `walk_float` | A failed suffix remains absent; a successful suffix prepends exactly one capture. Integer and finite-float tokens convert once to the corresponding numeric value; invalid input does not match that edge. |
| `walk_until` | Among eligible following literal anchors consuming one to eight tokens, compare complete suffix matches by literal count and keep the earliest at equal count. Capture exactly the original source span, including internal delimiters. |
| `walk`, `match_body`, `prefer` | A match consumes the entire token list; choose the most literal tokens, then literal/integer/float/word/until traversal order and the lowest ID for identical paths. Return precisely the ordered fields on that winning path. |
| `Main.step_from_text`, `Main.add_catalog` | The four historical marker tokens map to their four capture constructors and other tokens map to literal steps. Catalog rows require consecutive IDs and insertion in that order. |
| `Main.render_fields`, `Main.render` | Emit the selected ID followed by the ordered, typed capture labels or exactly `-` for a miss. |

These obligations are not alternate matcher implementations or executed
proofs. The historical `tests/matcher.test.mpl` and the manifest replay,
including the new negative control, must still execute. A false law,
checker crash, or regression of an active law is not an unsupported feature
to hide in this directory.
