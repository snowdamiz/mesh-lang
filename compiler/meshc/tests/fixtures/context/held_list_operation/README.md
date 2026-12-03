# Held checked list operation fixture

`projection.mpl` is a checked source-only test fixture, not a law. SHA-256:
`ad3e265cb790a88925a2a8a1a8844b403c8d2f3ce90e4cdf6f24ac3d99333631`.
The scope deliberately accepts only concrete public two-parameter functions
in the defining module, a direct checked `List.get(src.field, at)`, and
one of the exact source/MIR execution shapes in the test reader. It checks
source field declarations, ordered checked/native layouts, builtin call
identity, signed index type, and the actual selected or eager MIR body.
The original authentic Bind fixtures and their V0003 refusals remain intact.

The held dependent declarations use the actual existing structural list
family. Their operation and normal-result domain are functions of an
abstract **projected logical list**, signed index and independent stored
size, not of a reconstructed `ScanInput`. The selected logical-length
condition does not depend on `size`; the authentic `byte` guard does.
The latter is refuted as a sufficient normal-result domain by an empty
logical list with `size = 2, at = 0`. No coherent premise is invented.
The `-1` fallback is present only when the source branch selects it;
a failing get is missing, not a source integer or law result.

The logical list input must eventually be related to the actual runtime
view, not its backing buffer. `mesh_list_length` reads `list_len` and
`mesh_list_get` checks the same length before indexing `list_data`, which
follows a view's offset. Here the model inputs are only logical elements;
there is no runtime view extraction or proof of that representation.
The closed checks are not universal domain proofs or replayable source-law
proofs. Future admission must establish projection refinement, representable
signed length/index arithmetic, path definedness of both source bodies,
exact proof/replay identity, and the remaining `Bytes`, cross-module,
closure/loop and authored-proof support. The held feature is enabled for
compiler tests only; the ordinary verifier does not use this boundary.
