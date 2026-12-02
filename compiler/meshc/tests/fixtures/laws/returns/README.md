# Scalar continuation fixtures

`miner_tokens.mpl` is the unmodified whitespace-width declaration and its
two documentation lines, extracted from Bind commit
`4ee47f9f17cef5a497c37d6d24f86e6aade5bcdc`,
`lib/miner/miner_tokens.mpl` (Git blob
`dd979849895262cd5b2b9c897e87f33d090250c3`, bytes 734–1363 inclusive).
The rest of that module requires the Redact package; it is not part of this
isolated scalar obligation.

`whitespace.law` is the entire unmodified
`lib/miner/laws/whitespace.law` from that same commit (Git blob
`4317ecdf29edbab97467adf0100615f4e9729018`).

| Provenance | SHA-256 |
| --- | --- |
| Full original source blob | `6b38298f4597287cf7ce3a8139a98eecb94310d74edc497ef1b6ff4fe551f830` |
| Declaration fixture (630 bytes) | `da096947bdb6d534a03bf2f2f0d92d19b5a8d60062df6a48b1fc4156e41d1333` |
| Full law fixture (733 bytes) | `20df743089912e37ed6ea9a5a1c8a9be81a858016b421335b1352d2df1f6e2a7` |

The integration tests retain package `bind-miner`, module `MinerTokens`,
target `whitespace_width/3`, and the pre-existing requirement digest
`0f3e0fbe8ac98f2ea226e9086777bbaeab03335cafc8bd95bf25e171d897f735`.

The additional continuation fixture exercises nested branch returns,
fallthrough, pattern and let shadowing, overlapping guarded arms, and
an early-returning helper used in an arithmetic operand of its caller.
The separate expected law does not contain explicit returns.
