# M4 scalar circuit semantics

This note specifies the bit-level translator in
[`scalar_circuit.rs`](../../compiler/mesh-verify-core/src/scalar_circuit.rs).
It is a reviewable construction argument, not a mechanically checked proof
or a claim of corpus parity. The M4 implementation uses ordered BDD
certificates; the earlier scalar design's RUP proposal is not the format
implemented by this translator.

## Input and output interpretation

Validate the entire typed model before translation, including nodes not
reachable from the two outputs. All admitted operations are total. A Bool
has one bit. An Int has exactly 64 bits, least significant first; its unsigned
interpretation is `sum(bit[i] * 2^i)`, and its signed interpretation subtracts
`2^64` if bit 63 is set. The input-variable order is `(bit, input index)`,
with Bool present only at bit 0. Every typed input assignment maps to exactly
one Boolean assignment, and conversely. Inputs not used by either result
retain their positions in the input mapping.

A circuit is a topologically ordered sequence of constant, input, NOT, AND,
and XOR gates. Input gates refer to the variable positions in that mapping,
not to scalar model nodes. Each gate is a total Boolean function of the
preceding gates and/or the input variables. The disagreement output is XOR
of the two Boolean results, or OR of all 64 pairwise XORs of integer results.
Consequently it is true exactly when the modeled results differ.

## Primitive construction argument

For each topologically ordered model node, define its output bits as follows.
Induction over the model node order suffices once the primitive relations
below are established; each child was already translated.

- Literals are exact bit patterns; input nodes reuse the mapped input bits.
- Bool NOT/AND are gates; OR is `NOT(NOT a AND NOT b)`. Equality is the
  negation of disagreement and inequality is disagreement, at either sort.
- A conditional selects each output bit with `(c AND y) XOR (!c AND n)`.
  The two terms cannot both be true; this is the same truth function as OR.
- Addition uses `p = a_i XOR b_i`, `g = a_i AND b_i`, `s_i = p XOR c_i`,
  and `c_(i+1) = g XOR (p AND c_i)` with initial carry zero. Generate and
  propagated carry cannot both be true. The binary digit relation
  `a_i + b_i + c_i = s_i + 2*c_(i+1)` holds for all eight assignments.
  Summing weighted digit relations establishes addition modulo `2^64`;
  the carry beyond bit 63 is deliberately discarded.
- Subtraction uses addition of the complemented second word with initial
  carry one, since `~b + 1 = -b (mod 2^64)`. Negation is subtraction from
  zero. The formula includes the signed minimum without an exception.
- Multiplication sums the truncated rows `row_j = (a AND b_j) << j`.
  By distributivity over binary digits each row contributes `a*b_j*2^j`
  modulo `2^64`. Rows whose multiplier bit is identically false are zero;
  columns beyond the word width are multiples of `2^64` and irrelevant.
  Scalar evidence profile V3 recognizes either complete word as the
  constant `-3` before selecting a row operand. It constructs
  `x - (x << 2)` instead: set destination bits 0 and 1 to zero and
  copy source bit `i - 2` to destination bit `i` for `2 <= i < 64`.
  This is multiplication by four modulo `2^64` by the weighted digit
  interpretation; the existing subtraction implements `(1 - 4)x`.
  It neither performs signed host arithmetic nor assumes no wrap.
  The Lean lemmas `negativeThree_shift_bits` and `negativeThree_mul`
  establish the bit mapping and word equality at every width.
  They do not mechanically verify the Rust translation.
- Signed comparison flips just bit 63 in both words. This maps two's-complement
  signed order to unsigned order, since negative words are then below all
  nonnegative words, and within each half relative order is preserved. A
  less-than fold starts false and processes bits from low to high; if the
  next pair differs, its right bit is the new less-than result, otherwise
  the prior result is retained. The highest differing bit therefore decides
  order. Greater-than swaps operands; less-or-equal and greater-or-equal
  negate the opposite strict comparison.

## Sharing and simplifications

Gate identities use full structural keys, never hash equality. Commutative
AND/XOR operands are sorted by gate ID. The simplifications are ordinary
Boolean truth identities: double NOT; constant NOT; AND with zero, one,
self, or complement; XOR with zero, one, self, or complement; mux with a
constant condition or identical arms. Structural reuse of the exact gates
means repeat constructions denote the same function. Multiplication chooses
its row operand deterministically by nonzero-bit count and then full gate
IDs, using the commutativity of modular multiplication. This makes swapped
products share. Constant subtraction uses the exact wrapping negation of
its constant operand; subtracting a word from itself is zero. A selected
multiplier constant of `-1` permits modular negation. These word identities
hold for all 64-bit patterns, not just values without signed overflow.

### Exact bounded modular polynomial reuse

For validated Int nodes, the translator also attempts a sparse polynomial
normalization in `R = Z/(2^64)`. A key is an ordered list of distinct
monomials with nonzero `u64` coefficients; a monomial is a sorted multiset
of atom identities (including multiplicities). The empty monomial is one,
and the empty polynomial is zero. Literals have their exact bit-pattern
coefficient. Input atoms are identified by their positional input index,
not their node position or name. Each other Int-producing nonarithmetic
node (currently an Int select) has its own opaque atom identified by node
position, in a separate namespace from inputs. Even two different opaque
nodes with the same children are not equated by this polynomial pass.

For any typed assignment, assign each input atom its Int word and each
opaque atom the independently defined Int result of its model node, both
interpreted in `R`. Evaluate a monomial as the product of those atom values
and a polynomial as the sum of its coefficient-weighted products in `R`.
By induction on the validated model's topological order, every successfully
normalized key evaluates to the exact Int result of that node: addition
and subtraction combine coefficients of equal monomials, negation uses
wrapping additive inverse, and multiplication distributes over both sums,
concatenates and sorts the factor multisets, multiplies coefficients, and
collects like terms. Removing zero coefficients preserves the result.
Wrapping `u64` arithmetic implements precisely the coefficient operations
in `R`, including signed-limit bit patterns. Commutativity and associativity
of ring multiplication justify sorting factors, without identifying repeated
factors or using multiplicative cancellation.

If two full keys compare equal, the two polynomial evaluations agree for
**every** assignment, even if the opaque atoms happen to be correlated.
Since the earlier node's circuit word already denotes its model result by
induction, the current node may reuse that word without constructing its
arithmetic gates. The map uses full structural equality, never a digest-only
comparison; the first earlier node is chosen deterministically, independent
of hash-table iteration. Unequal keys imply nothing about semantic inequality:
polynomial functions over this finite ring can agree despite different
formal coefficients. There is no division, cancellation of nonunit factors,
assumption of no overflow, or signed-order rewrite. Boolean operations and
signed comparisons retain their bit-level translation.

This exact rewrite is deliberately incomplete. At most 64 nonzero monomials
may be accumulated in any intermediate key, each of degree at most 8.
A circuit-local budget of 1,000,000 normalization work units charges Int node
attempts, coefficient contributions (including vanished terms, with cost
proportional to the current sparse vector length), product visits, and key
processing. On exceeding any normalization limit, discard the entire
candidate and use ordinary bit-blasting; arithmetic descendants requiring
that missing key also fall back. An exhausted shared budget prevents further
normalization. No partial or missing key stands for zero. This bounds the
additional storage and expansion; the ordinary circuit limits still apply.
Allocations remain fallible and allocation failure is a translation error.

The normalization changed the deterministic circuit in evidence profile V2.
Profile V3 additionally changes the multiplication-by-minus-three circuit.
Both evidence checkers reconstruct the selected profile from the original
validated model. New standalone scalar evidence uses the pair
`(evidence_version, verifier_version) = (3, 3)`. Historical `(2, 2)`
standalone evidence selects the original V2 circuit exactly, including
the original multiplier row order. No other pair is supported. The
dependent V2 scalar proof rule and signed-library fixtures remain explicitly
pinned to V2; their positional evidence is not migrated.
The rewrite is a trusted exact translation rule, not an evidence producer
or a shortcut around checking: search must still supply and successfully
check a certificate for equivalence. Model and certificate wire schemas are
unchanged by this rule.

The final circuit discards gates outside the backwards dependency cone of
its disagreement output. The reverse mark pass follows every gate operand;
compaction preserves original topological order and consistently remaps
references. The removed gates cannot affect the output. This is particularly
important when two structurally identical products lead to disagreement
false: the BDD checker need not certify irrelevant intermediate products.
No gate ID is itself a Boolean value in the public circuit; only the
builder's internal constant IDs have that interpretation. The input mapping
is unchanged by compaction.

## Resource limits and trust boundary

The translator rejects models exceeding 4,096 input bits, 250,000 gates
(including intermediate gates before compaction), or 8,000,000 primitive
construction steps. Each primitive gate request is charged even when it is
simplified or reused, and multiplication row visits are charged as well.
Model validation separately bounds its input and node vectors. Construction
and compaction are iterative, with fixed-size word operations and bounded
vector/hash-table entries; translator allocations use fallible reservation.
Ordinary circuit translation failures return errors, including limits reached by
ultimately irrelevant intermediate computations. Normalization-only limits
merely decline the optimization as described above. These ceilings are
provisional implementation limits, not benchmark-derived acceptance targets.

The certificate checker reconstructs this same circuit from the model and
checks the BDD interpretation of its gates, independent of the search engine.
This construction is therefore part of the trusted base, alongside model
admission, validation and the certificate checker. The concrete model
evaluator does not depend on circuit construction or BDDs and provides an
independent check of reported disagreements. The focused translator tests
exercise exhaustive Bool assignments, every pair of signed four-bit values
at full machine width, signed limits, carry boundaries, deterministic generated
64-bit patterns, mux, constant arithmetic, sharing and resource failures.
Additional focused tests compare normalized and plain circuit evaluations to
the concrete model evaluator, exercise distributivity, associativity,
commutation, wrapping coefficient cancellation, opaque atom identity,
nonunit-cancellation and signed-order counterexamples, and normalization
budget fallback.
Testing is regression evidence, not a proof of translator correctness.
